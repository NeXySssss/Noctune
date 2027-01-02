import ActivityKit
import Foundation

public typealias NoctuneLaActionCallback = @convention(c) (Int32) -> Void

@available(iOS 16.1, *)
private final class NoctuneLiveActivityQueue: @unchecked Sendable {
    static let shared = NoctuneLiveActivityQueue()

    private enum Command {
        case update(NoctuneLiveActivityPayload, generation: UInt64)
        case end(immediate: Bool, generation: UInt64)
    }

    private let lock = NSLock()
    private var generation: UInt64 = 0
    private var pending: [Command] = []
    private var isDraining = false

    func enqueueUpdate(_ payload: NoctuneLiveActivityPayload) {
        lock.lock()
        generation &+= 1
        let cmdGen = generation
        if case .update = pending.last {
            pending.removeLast()
        }
        pending.append(.update(payload, generation: cmdGen))
        let shouldStart = startDrainingIfNeeded()
        lock.unlock()
        if shouldStart {
            startDrainLoop()
        }
    }

    func enqueueEnd(immediate: Bool) {
        lock.lock()
        generation &+= 1
        let cmdGen = generation
        pending.removeAll { command in
            if case .update = command { return true }
            return false
        }
        if case .end(let prevImmediate, _) = pending.last {
            pending.removeLast()
            pending.append(.end(immediate: prevImmediate || immediate, generation: cmdGen))
        } else {
            pending.append(.end(immediate: immediate, generation: cmdGen))
        }
        let shouldStart = startDrainingIfNeeded()
        lock.unlock()
        if shouldStart {
            startDrainLoop()
        }
    }

    private func startDrainingIfNeeded() -> Bool {
        if isDraining {
            return false
        }
        isDraining = true
        return true
    }

    private func popNext() -> Command? {
        lock.lock()
        defer { lock.unlock() }
        if pending.isEmpty {
            isDraining = false
            return nil
        }
        return pending.removeFirst()
    }

    private func isSuperseded(_ cmdGeneration: UInt64) -> Bool {
        lock.lock()
        let latest = generation
        lock.unlock()
        return cmdGeneration < latest
    }

    private func startDrainLoop() {
        Task.detached(priority: .userInitiated) { [self] in
            while let command = popNext() {
                switch command {
                case .update(let payload, let cmdGen):
                    if isSuperseded(cmdGen) {
                        continue
                    }
                    await NoctuneLiveActivityManager.shared.update(payload: payload)
                case .end(let immediate, _):
                    await NoctuneLiveActivityManager.shared.end(immediate: immediate)
                }
            }
        }
    }
}

@available(iOS 16.1, *)
private actor NoctuneLiveActivityManager {
    static let shared = NoctuneLiveActivityManager()

    private var currentActivity: Activity<NoctunePlaybackAttributes>?

    private func isUsable(_ activity: Activity<NoctunePlaybackAttributes>) -> Bool {
        switch activity.activityState {
        case .ended, .dismissed:
            return false
        default:
            return true
        }
    }

    func adoptExistingIfNeeded() async -> Activity<NoctunePlaybackAttributes>? {
        if let existing = currentActivity {
            if isUsable(existing) {
                return existing
            }
            currentActivity = nil
        }
        let liveActivities = Activity<NoctunePlaybackAttributes>.activities.filter { isUsable($0) }
        guard let first = liveActivities.first else {
            return nil
        }
        currentActivity = first
        if liveActivities.count > 1 {
            for extra in liveActivities.dropFirst() {
                await endActivity(extra, immediate: true)
            }
        }
        return first
    }

    private func clampStateForActivityKit(_ raw: NoctunePlaybackAttributes.ContentState) -> NoctunePlaybackAttributes.ContentState {
        var state = raw
        if let count = try? JSONEncoder().encode(state).count, count > 3800 {
            state.coverThumbBase64 = nil
        }
        return state
    }

    func update(payload: NoctuneLiveActivityPayload) async {
        guard ActivityAuthorizationInfo().areActivitiesEnabled else {
            return
        }
        guard payload.active, !payload.title.isEmpty else {
            await end(immediate: true)
            return
        }

        let state = clampStateForActivityKit(payload.toContentState())
        if let existing = await adoptExistingIfNeeded() {
            if #available(iOS 16.2, *) {
                let content = ActivityContent(state: state, staleDate: staleDate(for: state))
                await existing.update(content)
            } else {
                await existing.update(using: state)
            }
            if !isUsable(existing) {
                currentActivity = nil
            }
            return
        }

        let sessionId = payload.trackId.isEmpty ? UUID().uuidString : payload.trackId
        let attributes = NoctunePlaybackAttributes(sessionId: sessionId)
        do {
            if #available(iOS 16.2, *) {
                let content = ActivityContent(state: state, staleDate: staleDate(for: state))
                currentActivity = try Activity.request(
                    attributes: attributes,
                    content: content,
                    pushType: nil
                )
            } else {
                currentActivity = try Activity.request(
                    attributes: attributes,
                    contentState: state,
                    pushType: nil
                )
            }
        } catch {
            currentActivity = nil
        }
    }

    func end(immediate: Bool) async {
        let activities = Activity<NoctunePlaybackAttributes>.activities
        currentActivity = nil
        for act in activities {
            await endActivity(act, immediate: immediate)
        }
    }

    private func endActivity(_ activity: Activity<NoctunePlaybackAttributes>, immediate: Bool) async {
        if #available(iOS 16.2, *) {
            await activity.end(nil, dismissalPolicy: immediate ? .immediate : .default)
        } else {
            await activity.end(using: nil, dismissalPolicy: immediate ? .immediate : .default)
        }
    }

    private func staleDate(for state: NoctunePlaybackAttributes.ContentState) -> Date? {
        if let range = state.timerInterval {
            return range.upperBound.addingTimeInterval(30)
        }
        return Date().addingTimeInterval(600)
    }
}

@_cdecl("noctune_la_host_init")
public func noctune_la_host_init(_ callback: NoctuneLaActionCallback?) {
    NoctuneLiveActivityActionRouter.register { code in
        callback?(code)
    }
}

@_cdecl("noctune_la_host_is_supported")
public func noctune_la_host_is_supported() -> Bool {
    if #available(iOS 16.1, *) {
        return ActivityAuthorizationInfo().areActivitiesEnabled
    }
    return false
}

@_cdecl("noctune_la_host_update")
public func noctune_la_host_update(_ jsonUtf8: UnsafePointer<CChar>?) {
    guard let jsonUtf8 = jsonUtf8 else { return }
    let jsonStr = String(cString: jsonUtf8)
    guard let data = jsonStr.data(using: .utf8),
          let payload = try? JSONDecoder().decode(NoctuneLiveActivityPayload.self, from: data) else {
        return
    }
    if #available(iOS 16.1, *) {
        NoctuneLiveActivityQueue.shared.enqueueUpdate(payload)
    }
}

@_cdecl("noctune_la_host_end")
public func noctune_la_host_end(_ immediate: Bool) {
    if #available(iOS 16.1, *) {
        NoctuneLiveActivityQueue.shared.enqueueEnd(immediate: immediate)
    }
}
