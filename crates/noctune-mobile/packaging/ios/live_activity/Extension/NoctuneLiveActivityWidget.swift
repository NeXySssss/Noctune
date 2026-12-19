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
                .activityBackgroundTint(NoctuneMonolith.bg)
                .activitySystemActionForegroundColor(NoctuneMonolith.ivory)
                .widgetURL(URL(string: "noctune://player"))
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    NoctuneArtworkView(state: context.state, size: 50)
                        .padding(.leading, 4)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    VStack(alignment: .trailing, spacing: 4) {
                        if !context.state.qualityBadge.isEmpty {
                            Text(context.state.qualityBadge)
                                .font(.system(size: 10, weight: .semibold, design: .monospaced))
                                .foregroundColor(NoctuneMonolith.mint)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(NoctuneMonolith.mint.opacity(0.14))
                                .clipShape(Capsule())
                        }
                        if !context.state.modeTag.isEmpty || context.state.bpm > 0 {
                            let label = [
                                context.state.modeTag.isEmpty ? nil : context.state.modeTag,
                                context.state.bpm > 0 ? "\(context.state.bpm) BPM" : nil
                            ].compactMap { $0 }.joined(separator: " · ")
                            Text(label)
                                .font(.system(size: 10, weight: .medium, design: .monospaced))
                                .foregroundColor(Color(rgbHex: context.state.accentHex))
                                .lineLimit(1)
                        }
                    }
                    .padding(.trailing, 4)
                }
                DynamicIslandExpandedRegion(.center) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(context.state.title)
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundColor(NoctuneMonolith.ivory)
                            .lineLimit(1)
                        Text(context.state.artist)
                            .font(.system(size: 12))
                            .foregroundColor(NoctuneMonolith.secondary)
                            .lineLimit(1)
                        if !context.state.lyricCurrent.isEmpty {
                            Link(destination: URL(string: "noctune://lyrics")!) {
                                HStack(spacing: 6) {
                                    RoundedRectangle(cornerRadius: 1)
                                        .fill(Color(rgbHex: context.state.accentHex))
                                        .frame(width: 2, height: 12)
                                    Text(context.state.lyricCurrent)
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundColor(NoctuneMonolith.ivory.opacity(0.92))
                                        .lineLimit(1)
                                }
                            }
                            .padding(.top, 2)
                        }
                    }
                }
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(spacing: 8) {
                        NoctuneProgressRow(state: context.state, compact: true)
                        NoctuneTransportRow(state: context.state, compact: true)
                    }
                    .padding(.horizontal, 4)
                    .padding(.top, 4)
                }
            } compactLeading: {
                NoctuneArtworkView(state: context.state, size: 22)
            } compactTrailing: {
                NoctuneCompactWaveform(
                    isPlaying: context.state.isPlaying,
                    accent: Color(rgbHex: context.state.accentHex)
                )
            } minimal: {
                NoctuneArtworkView(state: context.state, size: 20)
            }
            .keylineTint(Color(rgbHex: context.state.accentHex))
            .widgetURL(URL(string: "noctune://player"))
        }
    }
}

private struct NoctuneLockScreenView: View {
    let state: NoctunePlaybackAttributes.ContentState

    private var accent: Color {
        Color(rgbHex: state.accentHex)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .center, spacing: 12) {
                NoctuneArtworkView(state: state, size: 48)

                VStack(alignment: .leading, spacing: 2) {
                    Text(state.title)
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundColor(NoctuneMonolith.ivory)
                        .lineLimit(1)
                    Text(state.artist)
                        .font(.system(size: 12))
                        .foregroundColor(NoctuneMonolith.secondary)
                        .lineLimit(1)
                }

                Spacer(minLength: 6)

                VStack(alignment: .trailing, spacing: 4) {
                    if !state.qualityBadge.isEmpty {
                        Text(state.qualityBadge)
                            .font(.system(size: 10, weight: .semibold, design: .monospaced))
                            .foregroundColor(NoctuneMonolith.mint)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(NoctuneMonolith.mint.opacity(0.14))
                            .clipShape(Capsule())
                    }
                    if !state.modeTag.isEmpty || state.bpm > 0 {
                        let meta = [
                            state.modeTag.isEmpty ? nil : state.modeTag,
                            state.bpm > 0 ? "\(state.bpm) BPM" : nil
                        ].compactMap { $0 }.joined(separator: " · ")
                        Text(meta)
                            .font(.system(size: 10, weight: .medium, design: .monospaced))
                            .foregroundColor(accent)
                            .lineLimit(1)
                    }
                }
            }

            if !state.lyricCurrent.isEmpty || !state.lyricNext.isEmpty {
                Link(destination: URL(string: "noctune://lyrics")!) {
                    HStack(alignment: .top, spacing: 8) {
                        RoundedRectangle(cornerRadius: 1)
                            .fill(accent)
                            .frame(width: 2)
                            .padding(.vertical, 2)
                        VStack(alignment: .leading, spacing: 2) {
                            if !state.lyricCurrent.isEmpty {
                                Text(state.lyricCurrent)
                                    .font(.system(size: 13, weight: .semibold))
                                    .foregroundColor(NoctuneMonolith.ivory)
                                    .lineLimit(1)
                            }
                            if !state.lyricNext.isEmpty {
                                Text(state.lyricNext)
                                    .font(.system(size: 11))
                                    .foregroundColor(NoctuneMonolith.muted)
                                    .lineLimit(1)
                            }
                        }
                        Spacer(minLength: 0)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }

            NoctuneProgressRow(state: state, compact: false)
            NoctuneTransportRow(state: state, compact: false)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
        .background(
            LinearGradient(
                colors: [
                    Color(rgbHex: state.secondaryHex, opacity: 0.55),
                    NoctuneMonolith.bg
                ],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
        )
    }
}

private struct NoctuneArtworkView: View {
    let state: NoctunePlaybackAttributes.ContentState
    let size: CGFloat

    var body: some View {
        if let cover = NoctuneLiveActivityAppGroup.loadCover(fileName: state.coverFileName) {
            Image(uiImage: cover)
                .resizable()
                .aspectRatio(contentMode: .fill)
                .frame(width: size, height: size)
                .clipShape(RoundedRectangle(cornerRadius: size * 0.22, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: size * 0.22, style: .continuous)
                        .stroke(Color.white.opacity(0.12), lineWidth: 0.5)
                )
        } else {
            // Free Apple ID fallback: bespoke glowing Monolith vinyl disc.
            let accent = Color(rgbHex: state.accentHex)
            ZStack {
                Circle()
                    .fill(
                        RadialGradient(
                            colors: [
                                accent.opacity(0.42),
                                Color(rgbHex: state.secondaryHex, opacity: 0.9),
                                NoctuneMonolith.surface
                            ],
                            center: .center,
                            startRadius: size * 0.08,
                            endRadius: size * 0.56
                        )
                    )
                Circle()
                    .stroke(Color.white.opacity(0.10), lineWidth: max(0.5, size * 0.02))
                    .frame(width: size * 0.78, height: size * 0.78)
                Circle()
                    .stroke(accent.opacity(0.55), lineWidth: max(0.75, size * 0.03))
                    .frame(width: size * 0.52, height: size * 0.52)
                Circle()
                    .fill(NoctuneMonolith.ivory)
                    .frame(width: size * 0.18, height: size * 0.18)
            }
            .frame(width: size, height: size)
        }
    }
}

private struct NoctuneCompactWaveform: View {
    let isPlaying: Bool
    let accent: Color

    var body: some View {
        if isPlaying {
            if #available(iOS 17.0, *) {
                Image(systemName: "waveform")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(accent)
                    .symbolEffect(.variableColor.iterative, options: .repeating)
            } else {
                Image(systemName: "waveform")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(accent)
            }
        } else {
            Image(systemName: "pause.fill")
                .font(.system(size: 11, weight: .semibold))
                .foregroundColor(NoctuneMonolith.secondary)
        }
    }
}

private struct NoctuneProgressRow: View {
    let state: NoctunePlaybackAttributes.ContentState
    let compact: Bool

    private var accent: Color {
        Color(rgbHex: state.accentHex)
    }

    var body: some View {
        VStack(spacing: compact ? 2 : 4) {
            if let range = state.timerInterval {
                ProgressView(timerInterval: range, countsDown: false) {
                    EmptyView()
                } currentValueLabel: {
                    EmptyView()
                }
                .progressViewStyle(.linear)
                .tint(accent)

                if !compact {
                    HStack {
                        Text(timerInterval: range, countsDown: false)
                            .font(.system(size: 10, design: .monospaced))
                            .foregroundColor(NoctuneMonolith.secondary)
                            .monospacedDigit()
                        Spacer()
                        Text(formatTime(state.durationSecs))
                            .font(.system(size: 10, design: .monospaced))
                            .foregroundColor(NoctuneMonolith.muted)
                            .monospacedDigit()
                    }
                }
            } else {
                let total = max(1.0, state.durationSecs)
                let value = min(max(0.0, state.elapsedSecs), total)
                ProgressView(value: value, total: total)
                    .progressViewStyle(.linear)
                    .tint(accent)

                if !compact {
                    HStack {
                        Text(formatTime(state.elapsedSecs))
                            .font(.system(size: 10, design: .monospaced))
                            .foregroundColor(NoctuneMonolith.secondary)
                            .monospacedDigit()
                        Spacer()
                        Text(formatTime(state.durationSecs))
                            .font(.system(size: 10, design: .monospaced))
                            .foregroundColor(NoctuneMonolith.muted)
                            .monospacedDigit()
                    }
                }
            }
        }
    }

    private func formatTime(_ secs: Double) -> String {
        guard secs.isFinite, secs > 0 else { return "0:00" }
        let whole = Int(secs.rounded(.down))
        return String(format: "%d:%02d", whole / 60, whole % 60)
    }
}

private struct NoctuneTransportRow: View {
    let state: NoctunePlaybackAttributes.ContentState
    let compact: Bool

    var body: some View {
        let iconSize: CGFloat = compact ? 14 : 16
        let playSize: CGFloat = compact ? 30 : 36
        HStack(spacing: compact ? 18 : 26) {
            NoctuneTransportButton(
                action: .toggleLike,
                systemImage: state.isLiked ? "heart.fill" : "heart",
                tint: state.isLiked ? Color(rgbHex: state.accentHex) : NoctuneMonolith.secondary,
                size: iconSize,
                isPrimaryPill: false,
                pillSize: playSize
            )
            NoctuneTransportButton(
                action: .previous,
                systemImage: "backward.fill",
                tint: NoctuneMonolith.ivory,
                size: iconSize,
                isPrimaryPill: false,
                pillSize: playSize
            )
            NoctuneTransportButton(
                action: .playPause,
                systemImage: state.isPlaying ? "pause.fill" : "play.fill",
                tint: NoctuneMonolith.bg,
                size: compact ? 13 : 15,
                isPrimaryPill: true,
                pillSize: playSize
            )
            NoctuneTransportButton(
                action: .next,
                systemImage: "forward.fill",
                tint: NoctuneMonolith.ivory,
                size: iconSize,
                isPrimaryPill: false,
                pillSize: playSize
            )
        }
        .frame(maxWidth: .infinity, alignment: .center)
    }
}

private struct NoctuneTransportButton: View {
    let action: NoctuneLiveActivityAction
    let systemImage: String
    let tint: Color
    let size: CGFloat
    let isPrimaryPill: Bool
    let pillSize: CGFloat

    @ViewBuilder
    private var iconLabel: some View {
        if isPrimaryPill {
            Image(systemName: systemImage)
                .font(.system(size: size, weight: .bold))
                .foregroundColor(tint)
                .frame(width: pillSize, height: pillSize)
                .background(NoctuneMonolith.ivory)
                .clipShape(Circle())
        } else {
            Image(systemName: systemImage)
                .font(.system(size: size, weight: .semibold))
                .foregroundColor(tint)
                .frame(width: 28, height: 28)
        }
    }

    var body: some View {
        if #available(iOS 17.0, *) {
            Button(intent: NoctunePlaybackActionIntent(action: action)) {
                iconLabel
            }
            .buttonStyle(.plain)
        } else {
            Link(destination: URL(string: "noctune://la/\(action.rawValue)")!) {
                iconLabel
            }
        }
    }
}
