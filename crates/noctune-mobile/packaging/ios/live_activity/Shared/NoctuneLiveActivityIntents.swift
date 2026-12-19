import AppIntents
import CoreFoundation
import Foundation

public enum NoctuneLiveActivityAction: String {
    case playPause = "play_pause"
    case next = "next"
    case previous = "prev"
    case toggleLike = "like"

    public var code: Int32 {
        switch self {
        case .playPause: return 1
        case .next: return 2
        case .previous: return 3
        case .toggleLike: return 4
        }
    }
}

public enum NoctuneLiveActivityActionRouter {
    private static let lock = NSLock()
    private static var handler: ((Int32) -> Void)?

    public static func register(_ callback: @escaping (Int32) -> Void) {
        lock.lock()
        handler = callback
        lock.unlock()
    }

    public static func dispatch(_ action: NoctuneLiveActivityAction) {
        lock.lock()
        let cb = handler
        lock.unlock()

        if let cb = cb {
            cb(action.code)
            return
        }

        // Cross-process fallback when the intent runs outside the host app's address space.
        let name = "\(NoctuneLiveActivityAppGroup.hostBundleIdentifier()).la.\(action.rawValue)"
        let center = CFNotificationCenterGetDarwinNotifyCenter()
        CFNotificationCenterPostNotification(
            center,
            CFNotificationName(name as CFString),
            nil,
            nil,
            true
        )
    }
}

@available(iOS 17.0, *)
public struct NoctunePlaybackActionIntent: LiveActivityIntent {
    public static var title: LocalizedStringResource = "Управление Noctune"
    public static var openAppWhenRun: Bool = false
    public static var isDiscoverable: Bool = false

    @Parameter(title: "Action")
    public var action: String

    public init() {
        self.action = NoctuneLiveActivityAction.playPause.rawValue
    }

    public init(action: NoctuneLiveActivityAction) {
        self.action = action.rawValue
    }

    public func perform() async throws -> some IntentResult {
        if let parsed = NoctuneLiveActivityAction(rawValue: action) {
            NoctuneLiveActivityActionRouter.dispatch(parsed)
        }
        return .result()
    }
}

@available(iOS 16.0, *)
public struct NoctuneLiveActivityIntentsPackage: AppIntentsPackage {
    public init() {}
}
