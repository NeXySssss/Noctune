//! Reusable Makepad primitives and custom widgets for Noctune mobile.

pub mod charts;
pub mod lists;
pub mod primitives;
pub mod seek_bar;
pub mod touch_pad;
pub mod wave_orb;
pub mod winter;

pub use charts::{DrawHourBar, HourChart};
pub use lists::{
    ChoiceList, EditorialCarousel, LibraryList, LyricsList, PlaylistsCarousel, QueueList,
    SearchList,
};
pub use primitives::{
    apply_player_rail_palette, handle_player_rail_actions, set_player_rail_active, set_seg_active,
    set_switch_visual, set_tab_visual, tint, tint_with_border, ArtCard, DjCurveCanvas,
    DrawDjCurve, DrawEnergyBar, DrawMiniProgressBar, EnergyArcViz, MiniProgressBar,
    PlayerRailTarget, PLAYER_RAIL_ITEMS,
};
pub use seek_bar::{DrawSeekBar, EqSlider, SeekBar, SeekBarAction, TRACK_PAD};
pub use touch_pad::{contact, tapped, touch_action, DrawPress, TouchAction, TouchPad};
pub use wave_orb::{DrawWaveOrb, WaveOrb};
pub use winter::{DrawWinter, Winter};

pub fn script_mod(vm: &mut makepad_widgets::ScriptVm) {
    crate::theme::script_mod(vm);
    touch_pad::script_mod(vm);
    seek_bar::script_mod(vm);
    charts::script_mod(vm);
    wave_orb::script_mod(vm);
    winter::script_mod(vm);
    primitives::script_mod(vm);
    lists::script_mod(vm);
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use makepad_widgets::*;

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
