//! Reusable Makepad primitives and custom widgets for Noctune mobile.

pub mod charts;
pub mod glass;
pub mod lists;
pub mod primitives;
pub mod qr_code;
pub mod route_stage;
pub mod seek_bar;
pub mod touch_pad;
pub mod wave_orb;
pub mod winter;

pub use charts::{DrawHourBar, HourChart};
pub use glass::{
    blend_srgb_rgb, concentric_half_radius, effective_scrim_alpha, gauss_env_disabled,
    min_scrim_alpha_for_contrast, visual_to_half_radius, worst_case_glass_contrast,
    GlassMaterialRole, GlassOpticalParams, NoctuneGlassPane, NoctuneGlassPaneRef,
    NoctuneGlassPaneWidgetRefExt, NoctuneOverlayHost, NoctuneOverlayHostRef,
    NoctuneOverlayHostWidgetRefExt,
};
pub use lists::{
    ArtistReleasesCarousel, ChartTracksCarousel, ChoiceList, EditorialCarousel, LibraryList,
    LyricsList, NewReleasesCarousel, PlaylistsCarousel, QueueList, SearchList,
};
pub use primitives::{
    apply_player_rail_palette, handle_player_rail_actions, set_player_rail_active, set_seg_active,
    set_switch_visual, set_tab_visual, tint, tint_with_border, ArtCard, DjCurveCanvas,
    DrawDjCurve, DrawEnergyBar, DrawMiniProgressBar, EnergyArcViz, MiniProgressBar,
    PlayerRailTarget, PLAYER_RAIL_ITEMS,
};
pub use qr_code::{DrawQrCell, QrCodeView, QrCodeViewRef, QrCodeViewWidgetRefExt};
pub use route_stage::{
    DrawEdgeShadow, DrawRouteTint, RouteStage, RouteStageAction, RouteStageRef, RouteStageWidgetRefExt,
};
pub use seek_bar::{DrawSeekBar, EqSlider, SeekBar, SeekBarAction, TRACK_PAD};
pub use touch_pad::{contact, tapped, touch_action, DrawPress, TouchAction, TouchPad};
pub use wave_orb::{DrawWaveOrb, WaveOrb};
pub use winter::{DrawWinter, Winter};

// The immediate parent may still be measuring its Fit height. Use the scroll
// viewport above it, from this draw, so reversing direction never uses a stale clip.
pub(crate) fn outside_viewport(cx: &makepad_widgets::Cx2d, walk: makepad_widgets::Walk) -> bool {
    let rect = cx.peek_walk_turtle(walk);
    let (lo, hi) = cx.turtle_ancestor_clip();
    outside_vertical_clip(rect.pos.y, rect.size.y, lo.y, hi.y)
}

fn outside_vertical_clip(y: f64, height: f64, top: f64, bottom: f64) -> bool {
    height.is_finite() && height > 0.0 && (y + height <= top || y >= bottom)
}

pub fn script_mod(vm: &mut makepad_widgets::ScriptVm) {
    crate::theme::script_mod(vm);
    glass::script_mod(vm);
    touch_pad::script_mod(vm);
    route_stage::script_mod(vm);
    seek_bar::script_mod(vm);
    charts::script_mod(vm);
    wave_orb::script_mod(vm);
    winter::script_mod(vm);
    primitives::script_mod(vm);
    qr_code::script_mod(vm);
    lists::script_mod(vm);
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use makepad_widgets::*;

    #[test]
    fn culling_retains_partial_rows_and_unmeasured_content() {
        let outside = |y, h| super::outside_vertical_clip(y, h, 24.0, 540.0);
        assert!(outside(-174.0, 198.0));
        assert!(outside(540.0, 198.0));
        assert!(!outside(-173.5, 198.0));
        assert!(!outside(539.5, 198.0));
        assert!(!outside(-720.0, f64::NAN));
        assert!(!outside(0.0, 720.0));
    }

    script_mod! {
        use mod.prelude.widgets.*
        use mod.widgets.*
        View{
            width: 360 height: 640 flow: Down
            WinterLayer{ bulbs: true }
            WaveOrb{}
            HourChart{}
            HourChart{ equalizer: true }
            SeekBar{}
            SeekBar{ waveform: true }
            RouteStage{}
            NoctuneGlassPane{}
            LiquidGlassDockPane{}
            LiquidGlassSheetPane{}
            LiquidGlassClearPill{}
            LiquidGlassRailPane{}
            NoctuneOverlayHost{}
            MiniProgressBar{}
            IvoryBtn{ content.label.text: "Ivory" }
            MatteBtn{ content.label.text: "Matte" }
            AccentBtn{ content.label.text: "OK" }
            SubtleBtn{ content.label.text: "Subtle" }
            VioletBtn{ content.label.text: "Violet" }
            DestructiveBtn{ content.label.text: "Delete" }
            GlassPill{ content.label.text: "Pill" }
            GoldBtn{ content.label.text: "Gold" }
            PlayerRail{}
            DjCurveView{}
            EnergyArcViz{}
            QrCodeView{}
            IconFolder{}
            IconStats{}
            IconSpark{}
            IconWave{}
            IconCopy{}
            IconMoon{}
            IconMoreDots{}
            SegBtn{}
            SegChip{}
            TextField{}
            ShelfCard{}
            FlatTrackRow{}
            PlaylistTrackRow{}
            ActiveTrackRow{}
            MiniCard{}
            ArtCard{}
            SettingsGroup{
                TogglePreference{}
                ChoicePreference{}
                ActionPreference{}
            }
            Band{}
            NewReleasesCarousel{}
            ChartTracksCarousel{}
            ArtistReleasesCarousel{}
            EditorialCarousel{}
            PlaylistsCarousel{}
            SearchList{}
            LibraryList{}
            QueueList{}
            LyricsList{}
            ChoiceList{}
        }
    }

    #[test]
    fn widgets_script_mod_evaluates_without_errors() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.with_vm(|vm| {
            crate::makepad_widgets::script_mod(vm);
            super::script_mod(vm);
            let val = self::script_mod(vm);
            let widget = WidgetRef::script_from_value(vm, val);
            assert_ne!(widget.widget_uid(), WidgetUid(0));
            let err = makepad_platform::shader_error::take();
            assert!(err.is_none(), "shader error in widgets: {err:?}");
        });
    }
}
