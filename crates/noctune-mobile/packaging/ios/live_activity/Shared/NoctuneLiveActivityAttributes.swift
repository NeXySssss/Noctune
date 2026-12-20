import ActivityKit
import Foundation
import SwiftUI
import UIKit

@available(iOS 16.1, *)
public struct NoctunePlaybackAttributes: ActivityAttributes {
    public struct ContentState: Codable, Hashable {
        public var trackId: String
        public var title: String
        public var artist: String
        public var nextTrack: String
        public var isPlaying: Bool
        public var isLiked: Bool
        public var durationSecs: Double
        public var elapsedSecs: Double
        public var anchorEpochSecs: Double
        public var playbackSpeed: Double
        public var lyricCurrent: String
        public var lyricNext: String
        public var qualityBadge: String
        public var modeTag: String
        public var bpm: Int
        public var accentHex: UInt32
        public var secondaryHex: UInt32
        public var coverFileName: String?
        public var coverThumbBase64: String?

        public init(
            trackId: String = "",
            title: String = "",
            artist: String = "",
            nextTrack: String = "",
            isPlaying: Bool = false,
            isLiked: Bool = false,
            durationSecs: Double = 0,
            elapsedSecs: Double = 0,
            anchorEpochSecs: Double = 0,
            playbackSpeed: Double = 1.0,
            lyricCurrent: String = "",
            lyricNext: String = "",
            qualityBadge: String = "",
            modeTag: String = "",
            bpm: Int = 0,
            accentHex: UInt32 = 0xFF6B2C,
            secondaryHex: UInt32 = 0x2A140B,
            coverFileName: String? = nil,
            coverThumbBase64: String? = nil
        ) {
            self.trackId = trackId
            self.title = title
            self.artist = artist
            self.nextTrack = nextTrack
            self.isPlaying = isPlaying
            self.isLiked = isLiked
            self.durationSecs = durationSecs
            self.elapsedSecs = elapsedSecs
            self.anchorEpochSecs = anchorEpochSecs
            self.playbackSpeed = playbackSpeed
            self.lyricCurrent = lyricCurrent
            self.lyricNext = lyricNext
            self.qualityBadge = qualityBadge
            self.modeTag = modeTag
            self.bpm = bpm
            self.accentHex = accentHex
            self.secondaryHex = secondaryHex
            self.coverFileName = coverFileName
            self.coverThumbBase64 = coverThumbBase64
        }

        public var timerInterval: ClosedRange<Date>? {
            guard isPlaying,
                  durationSecs.isFinite, durationSecs > 0,
                  anchorEpochSecs.isFinite, anchorEpochSecs > 0 else {
                return nil
            }
            let rate = playbackSpeed.isFinite ? max(0.25, min(4.0, playbackSpeed)) : 1.0
            let start = Date(timeIntervalSince1970: anchorEpochSecs)
            let end = start.addingTimeInterval(durationSecs / rate)
            guard end > start else { return nil }
            return start...end
        }
    }

    public var sessionId: String

    public init(sessionId: String) {
        self.sessionId = sessionId
    }
}

public struct NoctuneLiveActivityPayload: Decodable {
    public let active: Bool
    public let trackId: String
    public let title: String
    public let artist: String
    public let nextTrack: String?
    public let isPlaying: Bool
    public let isLiked: Bool
    public let durationSecs: Double
    public let elapsedSecs: Double
    public let anchorEpochSecs: Double
    public let playbackSpeed: Double
    public let lyricCurrent: String
    public let lyricNext: String
    public let qualityBadge: String
    public let modeTag: String
    public let bpm: Int
    public let accentHex: UInt32
    public let secondaryHex: UInt32
    public let coverFileName: String?
    public let coverThumbBase64: String?

    @available(iOS 16.1, *)
    public func toContentState() -> NoctunePlaybackAttributes.ContentState {
        NoctunePlaybackAttributes.ContentState(
            trackId: trackId,
            title: title,
            artist: artist,
            nextTrack: nextTrack ?? "",
            isPlaying: isPlaying,
            isLiked: isLiked,
            durationSecs: durationSecs,
            elapsedSecs: elapsedSecs,
            anchorEpochSecs: anchorEpochSecs,
            playbackSpeed: playbackSpeed,
            lyricCurrent: lyricCurrent,
            lyricNext: lyricNext,
            qualityBadge: qualityBadge,
            modeTag: modeTag,
            bpm: bpm,
            accentHex: accentHex,
            secondaryHex: secondaryHex,
            coverFileName: coverFileName,
            coverThumbBase64: coverThumbBase64
        )
    }
}

public enum NoctuneLiveActivityAppGroup {
    public static func hostBundleIdentifier() -> String {
        let bid = Bundle.main.bundleIdentifier ?? "ru.nexys.noctune"
        if bid.hasSuffix(".LiveActivity") {
            return String(bid.dropLast(".LiveActivity".count))
        }
        return bid
    }

    public static func identifier() -> String {
        if let configured = Bundle.main.object(forInfoDictionaryKey: "NoctuneAppGroupID") as? String,
           !configured.isEmpty {
            return configured
        }
        return "group.\(hostBundleIdentifier())"
    }

    public static func loadCover(fileName: String?, thumbBase64: String?) -> UIImage? {
        if let name = fileName, !name.isEmpty,
           !name.contains("/"), !name.contains(".."),
           let container = FileManager.default
               .containerURL(forSecurityApplicationGroupIdentifier: identifier()) {
            let url = container
                .appendingPathComponent("live_covers", isDirectory: true)
                .appendingPathComponent(name, isDirectory: false)
            if FileManager.default.fileExists(atPath: url.path),
               let img = UIImage(contentsOfFile: url.path) {
                return img
            }
        }
        if let b64 = thumbBase64, !b64.isEmpty,
           let data = Data(base64Encoded: b64),
           let img = UIImage(data: data) {
            return img
        }
        return nil
    }
}

public enum NoctuneMonolith {
    public static let mint = Color(rgbHex: 0x38D9A9)
    public static let amber = Color(rgbHex: 0xFF6B2C)
}

public extension Color {
    init(rgbHex: UInt32, opacity: Double = 1.0) {
        let r = Double((rgbHex >> 16) & 0xFF) / 255.0
        let g = Double((rgbHex >> 8) & 0xFF) / 255.0
        let b = Double(rgbHex & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: opacity)
    }
}
