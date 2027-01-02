use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicNewReleasesCarousel = mod.widgets.NewReleasesCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 16 right: 16}
            Card := mod.widgets.ClassicShelfCard{}
        }
    }

    mod.widgets.ClassicChartTracksCarousel = mod.widgets.ChartTracksCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 16 right: 16}
            Card := mod.widgets.ClassicShelfCard{}
        }
    }

    mod.widgets.ClassicArtistReleasesCarousel = mod.widgets.ArtistReleasesCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 16 right: 16}
            Card := mod.widgets.ClassicShelfCard{}
        }
    }

    mod.widgets.ClassicEditorialCarousel = mod.widgets.EditorialCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 16 right: 16}
            Card := mod.widgets.ClassicShelfCard{}
        }
    }

    mod.widgets.ClassicPlaylistsCarousel = mod.widgets.PlaylistsCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 16 right: 16}
            Card := mod.widgets.ClassicShelfCard{}
        }
    }

    mod.widgets.ClassicSearchList = mod.widgets.SearchListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 0
            scroll_bar: ScrollBar{}
            Item := mod.widgets.ClassicFlatTrackRow{}
            ActiveItem := mod.widgets.ClassicActiveTrackRow{}
            Empty := mod.widgets.ClassicEmptyRow{}
            BottomSpacer := View{ width: Fill height: 0 }
        }
    }

    mod.widgets.ClassicLibraryList = mod.widgets.LibraryListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 0
            scroll_bar: ScrollBar{}
            Item := mod.widgets.ClassicFlatTrackRow{}
            ActiveItem := mod.widgets.ClassicActiveTrackRow{}
            Empty := mod.widgets.ClassicEmptyRow{}
            BottomSpacer := View{ width: Fill height: 0 }
        }
    }

    mod.widgets.ClassicQueueList = mod.widgets.QueueListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 0
            scroll_bar: ScrollBar{}
            Item := mod.widgets.ClassicFlatTrackRow{}
            ActiveItem := mod.widgets.ClassicActiveTrackRow{}
            Empty := mod.widgets.ClassicEmptyRow{}
            BottomSpacer := View{ width: Fill height: 0 }
        }
    }

    mod.widgets.ClassicLyricsList = mod.widgets.LyricsListBase{
        classic: true
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 2
            scroll_bar: ScrollBar{}
            Line := mod.widgets.ClassicLyricsRow{}
            ActiveLine := mod.widgets.ClassicLyricsRow{}
            Empty := mod.widgets.ClassicEmptyRow{}
            BottomSpacer := View{ width: Fill height: 0 }
        }
    }

    mod.widgets.ClassicChoiceList = mod.widgets.ChoiceListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill spacing: 4
            scroll_bar: ScrollBar{}
            Shade := mod.widgets.ClassicShadeOption{}
            Interface := mod.widgets.ClassicInterfaceOption{}
            Option := mod.widgets.ClassicChoiceButton{}
            Current := mod.widgets.ClassicChoiceButton{
                draw_bg.color: #x514128
                draw_bg.border_color: #x8a6d38
                content.label.draw_text.color: #xffedc2
            }
            Destructive := mod.widgets.ClassicChoiceButton{
                draw_bg.color: #x52282e
                draw_bg.border_color: #x7a3a43
                content.label.draw_text.color: #xffdada
            }
        }
    }
}
