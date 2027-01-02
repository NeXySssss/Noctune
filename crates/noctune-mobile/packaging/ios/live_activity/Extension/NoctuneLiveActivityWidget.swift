import ActivityKit
import AppIntents
import SwiftUI
import WidgetKit

@main
struct NoctuneLiveActivityBundle: WidgetBundle {
    var body: some Widget {
        NoctuneLiveActivityWidget()
    }
}

struct NoctuneLiveActivityWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: NoctunePlaybackAttributes.self) { context in
            NoctuneLockScreenView(state: context.state)
                .activityBackgroundTint(Color.black.opacity(0.24))
                .activitySystemActionForegroundColor(.white)
                .widgetURL(URL(string: "noctune://player"))
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    if !context.state.qualityBadge.isEmpty {
                        NoctuneQualityPill(text: context.state.qualityBadge)
                            .padding(.leading, 4)
                    }
                }
                DynamicIslandExpandedRegion(.trailing) {
                    HStack(spacing: 6) {
                        if let modeLine = noctuneModeLine(for: context.state) {
                            Text(modeLine)
                                .font(.system(size: 10, weight: .medium, design: .monospaced))
                                .foregroundColor(Color(rgbHex: context.state.accentHex))
                                .lineLimit(1)
                        }
                        NoctuneWaveformGlyph(
                            isPlaying: context.state.isPlaying,
                            accent: Color(rgbHex: context.state.accentHex),
                            size: 13
                        )
                    }
                    .padding(.trailing, 4)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(alignment: .leading, spacing: 8) {
                        HStack(alignment: .center, spacing: 10) {
                            NoctuneArtworkView(state: context.state, size: 44, cornerRadius: 10)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(context.state.title)
                                    .font(.system(size: 15, weight: .semibold))
                                    .foregroundColor(.white)
                                    .lineLimit(1)
                                Text(context.state.artist)
                                    .font(.system(size: 12.5))
                                    .foregroundColor(.white.opacity(0.64))
                                    .lineLimit(1)
                            }
                            Spacer(minLength: 6)
                            NoctuneActionButton(action: .toggleLike) {
                                Image(systemName: context.state.isLiked ? "heart.fill" : "heart")
                                    .font(.system(size: 17, weight: .medium))
                                    .foregroundColor(
                                        context.state.isLiked
                                            ? Color(rgbHex: context.state.accentHex)
                                            : .white.opacity(0.70)
                                    )
                                    .frame(width: 30, height: 30)
                            }
                        }

                        if !context.state.lyricCurrent.isEmpty {
                            let lyricRow = HStack(spacing: 6) {
                                RoundedRectangle(cornerRadius: 1)
                                    .fill(Color(rgbHex: context.state.accentHex))
                                    .frame(width: 2, height: 14)
                                Text(context.state.lyricCurrent)
                                    .font(.system(size: 13, weight: .medium))
                                    .foregroundColor(.white.opacity(0.94))
                                    .lineLimit(1)
                                Spacer(minLength: 0)
                            }
                            if let url = NoctuneLiveActivityURLs.lyrics {
                                Link(destination: url) {
                                    lyricRow
                                }
                            } else {
                                lyricRow
                            }
                        }

                        NoctuneInlineProgressRow(state: context.state)
                        NoctuneNativeTransportRow(state: context.state)
                    }
                    .padding(.horizontal, 6)
                    .padding(.top, 2)
                }
            } compactLeading: {
                NoctuneArtworkView(state: context.state, size: 22, cornerRadius: 6)
            } compactTrailing: {
                NoctuneWaveformGlyph(
                    isPlaying: context.state.isPlaying,
                    accent: Color(rgbHex: context.state.accentHex),
                    size: 12
                )
            } minimal: {
                NoctuneArtworkView(state: context.state, size: 20, cornerRadius: 5)
            }
            .keylineTint(Color(rgbHex: context.state.accentHex))
            .widgetURL(URL(string: "noctune://player"))
        }
    }
}

private enum NoctuneLiveActivityURLs {
    static let lyrics = URL(string: "noctune://lyrics")

    static func action(_ action: NoctuneLiveActivityAction) -> URL? {
        URL(string: "noctune://la/\(action.rawValue)")
    }
}

private func noctuneModeLine(for state: NoctunePlaybackAttributes.ContentState) -> String? {
    var parts: [String] = []
    if !state.modeTag.isEmpty { parts.append(state.modeTag) }
    if state.bpm > 0 { parts.append("\(state.bpm) BPM") }
    return parts.isEmpty ? nil : parts.joined(separator: " · ")
}

/// Liquid Glass Lock Screen companion: never duplicates the system player's transport/scrubber.
private struct NoctuneLockScreenView: View {
    let state: NoctunePlaybackAttributes.ContentState

    private var accent: Color {
        Color(rgbHex: state.accentHex)
    }

    private var hasLyrics: Bool {
        !state.lyricCurrent.isEmpty || !state.lyricNext.isEmpty
    }

    var body: some View {
        if hasLyrics {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 8) {
                    NoctuneArtworkView(state: state, size: 26, cornerRadius: 6)
                    Text(state.title)
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundColor(.white.opacity(0.86))
                        .lineLimit(1)
                    if !state.qualityBadge.isEmpty {
                        NoctuneQualityPill(text: state.qualityBadge)
                    }
                    if let modeLine = noctuneModeLine(for: state) {
                        Text(modeLine)
                            .font(.system(size: 10, weight: .medium, design: .monospaced))
                            .foregroundColor(accent)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 4)
                    NoctuneActionButton(action: .toggleLike) {
                        Image(systemName: state.isLiked ? "heart.fill" : "heart")
                            .font(.system(size: 16, weight: .medium))
                            .foregroundColor(state.isLiked ? accent : .white.opacity(0.68))
                            .frame(width: 28, height: 28)
                    }
                }

                let lyricsBlock = HStack(alignment: .top, spacing: 9) {
                    RoundedRectangle(cornerRadius: 1.5)
                        .fill(accent)
                        .frame(width: 3)
                        .padding(.vertical, 2)
                    VStack(alignment: .leading, spacing: 3) {
                        if !state.lyricCurrent.isEmpty {
                            Text(state.lyricCurrent)
                                .font(.system(size: 17, weight: .semibold))
                                .foregroundColor(.white)
                                .lineLimit(2)
                                .multilineTextAlignment(.leading)
                        }
                        if !state.lyricNext.isEmpty {
                            Text(state.lyricNext)
                                .font(.system(size: 14))
                                .foregroundColor(.white.opacity(0.55))
                                .lineLimit(1)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                if let url = NoctuneLiveActivityURLs.lyrics {
                    Link(destination: url) {
                        lyricsBlock
                    }
                } else {
                    lyricsBlock
                }

                if !state.nextTrack.isEmpty {
                    Text("Далее · \(state.nextTrack)")
                        .font(.system(size: 11.5))
                        .foregroundColor(.white.opacity(0.50))
                        .lineLimit(1)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 14)
        } else {
            let modeLine = noctuneModeLine(for: state)
            let trackLine = state.artist.isEmpty ? state.title : "\(state.title) — \(state.artist)"
            HStack(alignment: .center, spacing: 12) {
                NoctuneArtworkView(state: state, size: 46, cornerRadius: 10)

                VStack(alignment: .leading, spacing: 3) {
                    if !state.qualityBadge.isEmpty || modeLine != nil {
                        HStack(spacing: 6) {
                            if !state.qualityBadge.isEmpty {
                                NoctuneQualityPill(text: state.qualityBadge)
                            }
                            if let modeLine {
                                Text(modeLine)
                                    .font(.system(size: 10, weight: .medium, design: .monospaced))
                                    .foregroundColor(accent)
                                    .lineLimit(1)
                            }
                        }
                    }
                    Text(trackLine)
                        .font(.system(size: 13.5, weight: .medium))
                        .foregroundColor(.white.opacity(0.86))
                        .lineLimit(1)
                    if !state.nextTrack.isEmpty {
                        Text("Далее · \(state.nextTrack)")
                            .font(.system(size: 11.5))
                            .foregroundColor(.white.opacity(0.50))
                            .lineLimit(1)
                    }
                }

                Spacer(minLength: 6)

                HStack(spacing: 12) {
                    NoctuneActionButton(action: .toggleLike) {
                        Image(systemName: state.isLiked ? "heart.fill" : "heart")
                            .font(.system(size: 18, weight: .medium))
                            .foregroundColor(state.isLiked ? accent : .white.opacity(0.70))
                            .frame(width: 30, height: 30)
                    }
                    NoctuneWaveformGlyph(
                        isPlaying: state.isPlaying,
                        accent: accent,
                        size: 15
                    )
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
        }
    }
}

private struct NoctuneQualityPill: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 10, weight: .semibold, design: .monospaced))
            .foregroundColor(NoctuneMonolith.mint)
            .padding(.horizontal, 6.5)
            .padding(.vertical, 2)
            .background(NoctuneMonolith.mint.opacity(0.16))
            .clipShape(Capsule())
            .lineLimit(1)
    }
}

private final class NoctuneCachedCover: NSObject {
    let image: UIImage?
    let createdAt: CFAbsoluteTime

    init(image: UIImage?) {
        self.image = image
        self.createdAt = CFAbsoluteTimeGetCurrent()
    }
}

private enum NoctuneArtworkCache {
    private static let missTTLSeconds: CFAbsoluteTime = 2.0
    private static let maxKeyUTF8Bytes = 16_384
    private static let cache: NSCache<NSString, NoctuneCachedCover> = {
        let c = NSCache<NSString, NoctuneCachedCover>()
        c.countLimit = 8
        c.totalCostLimit = 4 * 1024 * 1024
        return c
    }()

    static func load(trackId: String, fileName: String?, thumbBase64: String?) -> UIImage? {
        let f = fileName ?? ""
        let t = thumbBase64 ?? ""
        guard !f.isEmpty || !t.isEmpty else { return nil }

        let keyString = "\(trackId.utf8.count):\(trackId)|\(f.utf8.count):\(f)|\(t.utf8.count):\(t)"
        let cacheKey: NSString? = keyString.utf8.count <= maxKeyUTF8Bytes ? (keyString as NSString) : nil

        if let cacheKey, let cached = cache.object(forKey: cacheKey) {
            if let image = cached.image {
                return image
            }
            if CFAbsoluteTimeGetCurrent() - cached.createdAt < missTTLSeconds {
                return nil
            }
        }

        let loaded = NoctuneLiveActivityAppGroup.loadCover(fileName: fileName, thumbBase64: thumbBase64)
        if let cacheKey {
            let cost: Int
            if let loaded {
                let maxCost = 4 * 1024 * 1024
                let pixels = Double(loaded.size.width) * Double(loaded.size.height) * Double(loaded.scale) * Double(loaded.scale) * 4.0
                cost = pixels.isFinite && pixels > 0 ? Int(min(pixels, Double(maxCost))) : 0
            } else {
                cost = 0
            }
            cache.setObject(NoctuneCachedCover(image: loaded), forKey: cacheKey, cost: cost)
        }
        return loaded
    }
}

private struct NoctuneArtworkView: View {
    private let cover: UIImage?
    private let size: CGFloat
    private let cornerRadius: CGFloat

    init(state: NoctunePlaybackAttributes.ContentState, size: CGFloat, cornerRadius: CGFloat) {
        self.cover = NoctuneArtworkCache.load(
            trackId: state.trackId,
            fileName: state.coverFileName,
            thumbBase64: state.coverThumbBase64
        )
        self.size = size
        self.cornerRadius = cornerRadius
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        if let cover {
            Image(uiImage: cover)
                .resizable()
                .aspectRatio(contentMode: .fill)
                .frame(width: size, height: size)
                .clipShape(shape)
                .overlay(shape.stroke(Color.white.opacity(0.16), lineWidth: 0.5))
        } else {
            ZStack {
                shape.fill(Color.white.opacity(0.09))
                Image(systemName: "music.note")
                    .font(.system(size: size * 0.44, weight: .medium))
                    .foregroundColor(.white.opacity(0.62))
            }
            .frame(width: size, height: size)
            .overlay(shape.stroke(Color.white.opacity(0.14), lineWidth: 0.5))
        }
    }
}

private struct NoctuneWaveformGlyph: View {
    let isPlaying: Bool
    let accent: Color
    let size: CGFloat

    var body: some View {
        if isPlaying {
            if #available(iOS 17.0, *) {
                Image(systemName: "waveform")
                    .font(.system(size: size, weight: .semibold))
                    .foregroundColor(accent)
                    .symbolEffect(.variableColor.iterative, options: .repeating)
            } else {
                Image(systemName: "waveform")
                    .font(.system(size: size, weight: .semibold))
                    .foregroundColor(accent)
            }
        } else {
            Image(systemName: "pause.fill")
                .font(.system(size: max(10, size - 1), weight: .semibold))
                .foregroundColor(.white.opacity(0.55))
        }
    }
}

private struct NoctuneInlineProgressRow: View {
    let state: NoctunePlaybackAttributes.ContentState

    private var minTimestampWidth: CGFloat {
        let maxSecs = max(
            state.durationSecs.isFinite ? state.durationSecs : 0,
            state.elapsedSecs.isFinite ? state.elapsedSecs : 0
        )
        if maxSecs >= 3600 { return 48 }
        if maxSecs >= 600 { return 38 }
        return 34
    }

    var body: some View {
        let minWidth = minTimestampWidth
        HStack(spacing: 8) {
            if let range = state.timerInterval {
                Text(timerInterval: range, countsDown: false)
                    .font(.system(size: 10, design: .monospaced))
                    .foregroundColor(.white.opacity(0.62))
                    .monospacedDigit()
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
                    .frame(minWidth: minWidth, alignment: .leading)

                ProgressView(timerInterval: range, countsDown: false) {
                    EmptyView()
                } currentValueLabel: {
                    EmptyView()
                }
                .progressViewStyle(.linear)
                .tint(.white)
            } else {
                let total = max(1.0, state.durationSecs.isFinite ? state.durationSecs : 0.0)
                let elapsed = state.elapsedSecs.isFinite ? state.elapsedSecs : 0.0
                let value = min(max(0.0, elapsed), total)
                Text(formatTime(state.elapsedSecs))
                    .font(.system(size: 10, design: .monospaced))
                    .foregroundColor(.white.opacity(0.62))
                    .monospacedDigit()
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
                    .frame(minWidth: minWidth, alignment: .leading)

                ProgressView(value: value, total: total)
                    .progressViewStyle(.linear)
                    .tint(.white)
            }

            Text(formatTime(state.durationSecs))
                .font(.system(size: 10, design: .monospaced))
                .foregroundColor(.white.opacity(0.50))
                .monospacedDigit()
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
                .frame(minWidth: minWidth, alignment: .trailing)
        }
    }

    private func formatTime(_ secs: Double) -> String {
        guard secs.isFinite, secs > 0 else { return "0:00" }
        let clamped = min(secs, Double(Int.max / 2))
        let whole = Int(clamped.rounded(.down))
        let hours = whole / 3600
        let minutes = (whole % 3600) / 60
        let seconds = whole % 60
        if hours > 0 {
            return String(format: "%d:%02d:%02d", hours, minutes, seconds)
        }
        return String(format: "%d:%02d", minutes, seconds)
    }
}

private struct NoctuneNativeTransportRow: View {
    let state: NoctunePlaybackAttributes.ContentState

    var body: some View {
        HStack(spacing: 44) {
            NoctuneActionButton(action: .previous) {
                Image(systemName: "backward.fill")
                    .font(.system(size: 19, weight: .semibold))
                    .foregroundColor(.white)
                    .frame(width: 32, height: 32)
            }
            NoctuneActionButton(action: .playPause) {
                Image(systemName: state.isPlaying ? "pause.fill" : "play.fill")
                    .font(.system(size: 25, weight: .bold))
                    .foregroundColor(.white)
                    .frame(width: 36, height: 36)
            }
            NoctuneActionButton(action: .next) {
                Image(systemName: "forward.fill")
                    .font(.system(size: 19, weight: .semibold))
                    .foregroundColor(.white)
                    .frame(width: 32, height: 32)
            }
        }
        .frame(maxWidth: .infinity, alignment: .center)
        .padding(.bottom, 2)
    }
}

private struct NoctuneActionButton<Label: View>: View {
    let action: NoctuneLiveActivityAction
    @ViewBuilder let label: () -> Label

    var body: some View {
        if #available(iOS 17.0, *) {
            Button(intent: NoctunePlaybackActionIntent(action: action)) {
                label()
            }
            .buttonStyle(.plain)
        } else {
            if let url = NoctuneLiveActivityURLs.action(action) {
                Link(destination: url) {
                    label()
                }
            } else {
                label()
            }
        }
    }
}
