#import <Foundation/Foundation.h>
#import <MediaPlayer/MediaPlayer.h>
#import <UIKit/UIKit.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>

typedef void (*NoctuneIosMediaCallback)(int32_t event_kind, int64_t arg);

enum {
    NOCTUNE_IOS_EVT_PLAY = 1,
    NOCTUNE_IOS_EVT_PAUSE = 2,
    NOCTUNE_IOS_EVT_PLAY_PAUSE = 3,
    NOCTUNE_IOS_EVT_STOP = 4,
    NOCTUNE_IOS_EVT_NEXT = 5,
    NOCTUNE_IOS_EVT_PREVIOUS = 6,
    NOCTUNE_IOS_EVT_SET_POSITION_US = 7,
    NOCTUNE_IOS_EVT_TOGGLE_LIKE = 8,
};

static NoctuneIosMediaCallback g_ios_cb = NULL;
static BOOL g_ios_commands_initialized = NO;
static MPMediaItemArtwork *g_cached_artwork = nil;

static void ensure_ios_media_initialized_on_main(void) {
    if (g_ios_commands_initialized) {
        return;
    }
    g_ios_commands_initialized = YES;

    [[UIApplication sharedApplication] beginReceivingRemoteControlEvents];

    MPRemoteCommandCenter *cc = [MPRemoteCommandCenter sharedCommandCenter];

    cc.playCommand.enabled = YES;
    [cc.playCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_ios_cb) g_ios_cb(NOCTUNE_IOS_EVT_PLAY, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.pauseCommand.enabled = YES;
    [cc.pauseCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_ios_cb) g_ios_cb(NOCTUNE_IOS_EVT_PAUSE, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.togglePlayPauseCommand.enabled = YES;
    [cc.togglePlayPauseCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_ios_cb) g_ios_cb(NOCTUNE_IOS_EVT_PLAY_PAUSE, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.stopCommand.enabled = YES;
    [cc.stopCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_ios_cb) g_ios_cb(NOCTUNE_IOS_EVT_STOP, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.nextTrackCommand.enabled = YES;
    [cc.nextTrackCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_ios_cb) g_ios_cb(NOCTUNE_IOS_EVT_NEXT, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.previousTrackCommand.enabled = YES;
    [cc.previousTrackCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_ios_cb) g_ios_cb(NOCTUNE_IOS_EVT_PREVIOUS, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.changePlaybackPositionCommand.enabled = YES;
    [cc.changePlaybackPositionCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        if ([event isKindOfClass:[MPChangePlaybackPositionCommandEvent class]]) {
            MPChangePlaybackPositionCommandEvent *posEv = (MPChangePlaybackPositionCommandEvent *)event;
            double secs = isfinite(posEv.positionTime) && posEv.positionTime >= 0.0 ? posEv.positionTime : 0.0;
            int64_t posUs = (int64_t)llround(secs * 1000000.0);
            if (g_ios_cb) g_ios_cb(NOCTUNE_IOS_EVT_SET_POSITION_US, posUs);
            return MPRemoteCommandHandlerStatusSuccess;
        }
        return MPRemoteCommandHandlerStatusCommandFailed;
    }];

    cc.likeCommand.localizedTitle = @"Нравится";
    cc.likeCommand.localizedShortTitle = @"Нравится";
    cc.likeCommand.enabled = NO;
    cc.likeCommand.active = NO;
    [cc.likeCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_ios_cb) g_ios_cb(NOCTUNE_IOS_EVT_TOGGLE_LIKE, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];
}

void noctune_ios_media_init(NoctuneIosMediaCallback cb) {
    g_ios_cb = cb;
    dispatch_async(dispatch_get_main_queue(), ^{
        ensure_ios_media_initialized_on_main();
    });
}

void noctune_ios_media_update(
    int32_t status,
    const char *title_c,
    const char *artist_c,
    const char *album_c,
    const char *art_path_c,
    bool art_changed,
    double duration_secs,
    double position_secs,
    double playback_speed,
    bool can_next,
    bool can_prev,
    bool is_liked
) {
    NSString *title = title_c ? [NSString stringWithUTF8String:title_c] : @"";
    NSString *artist = artist_c ? [NSString stringWithUTF8String:artist_c] : @"";
    NSString *album = album_c ? [NSString stringWithUTF8String:album_c] : @"";
    NSString *artPath = art_path_c ? [NSString stringWithUTF8String:art_path_c] : @"";

    // Decode cover file off the UI thread so Lock Screen updates never hitch ProMotion rendering.
    UIImage *decodedArt = nil;
    if (art_changed && artPath.length > 0) {
        decodedArt = [UIImage imageWithContentsOfFile:artPath];
    }

    dispatch_async(dispatch_get_main_queue(), ^{
        ensure_ios_media_initialized_on_main();

        if (art_changed) {
            if (decodedArt != nil && decodedArt.size.width > 0.0 && decodedArt.size.height > 0.0) {
                UIImage *img = decodedArt;
                g_cached_artwork = [[MPMediaItemArtwork alloc] initWithBoundsSize:img.size
                                                                   requestHandler:^UIImage * _Nonnull(CGSize size) {
                    (void)size;
                    return img;
                }];
            } else {
                g_cached_artwork = nil;
            }
        }

        BOOL hasTrack = (status != 0 && title.length > 0);
        MPRemoteCommandCenter *cc = [MPRemoteCommandCenter sharedCommandCenter];
        cc.nextTrackCommand.enabled = (hasTrack && can_next) ? YES : NO;
        cc.previousTrackCommand.enabled = (hasTrack && can_prev) ? YES : NO;
        cc.changePlaybackPositionCommand.enabled = (hasTrack && duration_secs > 0.0) ? YES : NO;
        cc.likeCommand.enabled = hasTrack;
        cc.likeCommand.active = (hasTrack && is_liked) ? YES : NO;

        MPNowPlayingInfoCenter *center = [MPNowPlayingInfoCenter defaultCenter];
        if (!hasTrack) {
            center.nowPlayingInfo = nil;
            return;
        }

        double safeRate = (isfinite(playback_speed) && playback_speed > 0.05 && playback_speed <= 4.0)
            ? playback_speed
            : 1.0;

        NSMutableDictionary *info = [NSMutableDictionary dictionary];
        info[MPNowPlayingInfoPropertyMediaType] = @(MPNowPlayingInfoMediaTypeAudio);
        info[MPNowPlayingInfoPropertyIsLiveStream] = @(NO);
        info[MPMediaItemPropertyTitle] = title;
        if (artist.length > 0) {
            info[MPMediaItemPropertyArtist] = artist;
        }
        if (album.length > 0) {
            info[MPMediaItemPropertyAlbumTitle] = album;
        }
        if (isfinite(duration_secs) && duration_secs > 0.0) {
            info[MPMediaItemPropertyPlaybackDuration] = @(duration_secs);
        }
        info[MPNowPlayingInfoPropertyElapsedPlaybackTime] = @(isfinite(position_secs) && position_secs >= 0.0 ? position_secs : 0.0);
        info[MPNowPlayingInfoPropertyDefaultPlaybackRate] = @(safeRate);
        info[MPNowPlayingInfoPropertyPlaybackRate] = @(status == 1 ? safeRate : 0.0);
        if (g_cached_artwork != nil) {
            info[MPMediaItemPropertyArtwork] = g_cached_artwork;
        }

        // Note: on iOS, system infers Playing/Paused from AVAudioSession + PlaybackRate;
        // do NOT set center.playbackState (macOS-only private entitlement on iOS).
        center.nowPlayingInfo = info;
    });
}

void noctune_ios_media_seeked(double position_secs) {
    double safePos = (isfinite(position_secs) && position_secs >= 0.0) ? position_secs : 0.0;
    dispatch_async(dispatch_get_main_queue(), ^{
        MPNowPlayingInfoCenter *center = [MPNowPlayingInfoCenter defaultCenter];
        NSDictionary *cur = center.nowPlayingInfo;
        if (cur != nil) {
            NSMutableDictionary *next = [cur mutableCopy];
            next[MPNowPlayingInfoPropertyElapsedPlaybackTime] = @(safePos);
            center.nowPlayingInfo = next;
        }
    });
}
