import ActivityKit
import Foundation

public typealias NoctuneLaActionCallback = @convention(c) (Int32) -> Void

@available(iOS 16.1, *)
private actor NoctuneLiveActivityManager {
    static let shared = NoctuneLiveActivityManager()

    private var currentActivity: Activity<NoctunePlaybackAttributes>?
    private var lastSessionId: String?

    func adoptExistingIfNeeded() -> Activity<NoctunePlaybackAttributes>? {
        if let existing = currentActivity {
            return existing
        }
        let activities = Activity<NoctunePlaybackAttributes>.activities
        guard let first = activities.first else {
            return nil
        }
        currentActivity = first
        if activities.count > 1 {
            for extra in activities.dropFirst() {
                Task {
                    await self.endActivity(extra, immediate: true)
                }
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
        if let existing = adoptExistingIfNeeded() {
            if #available(iOS 16.2, *) {
                let content = ActivityContent(state: state, staleDate: staleDate(for: state))
                await existing.update(content)
            } else {
                await existing.update(using: state)
            }
            return
        }

        let sessionId = payload.trackId.isEmpty ? UUID().uuidString : payload.trackId
        lastSessionId = sessionId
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
        lastSessionId = nil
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
        Task {
            await NoctuneLiveActivityManager.shared.update(payload: payload)
        }
    }
}

@_cdecl("noctune_la_host_end")
public func noctune_la_host_end(_ immediate: Bool) {
    if #available(iOS 16.1, *) {
        Task {
            await NoctuneLiveActivityManager.shared.end(immediate: immediate)
        }
    }
}
