#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <MediaPlayer/MediaPlayer.h>
#include <stdbool.h>
#include <stdint.h>

typedef void (*YmMediaCallback)(int32_t event_kind, int64_t arg);

enum {
    YM_EVT_PLAY = 1,
    YM_EVT_PAUSE = 2,
    YM_EVT_PLAY_PAUSE = 3,
    YM_EVT_STOP = 4,
    YM_EVT_NEXT = 5,
    YM_EVT_PREVIOUS = 6,
    YM_EVT_SET_POSITION_US = 7,
};

static YmMediaCallback g_cb = NULL;
static BOOL g_initialized = NO;
static NSString *g_cachedArtPath = nil;
static MPMediaItemArtwork *g_cachedArtwork = nil;

static void register_commands_on_main(void) {
    if (g_initialized) {
        return;
    }
    g_initialized = YES;

    MPRemoteCommandCenter *cc = [MPRemoteCommandCenter sharedCommandCenter];

    cc.playCommand.enabled = YES;
    [cc.playCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(YM_EVT_PLAY, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.pauseCommand.enabled = YES;
    [cc.pauseCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(YM_EVT_PAUSE, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.togglePlayPauseCommand.enabled = YES;
    [cc.togglePlayPauseCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(YM_EVT_PLAY_PAUSE, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.stopCommand.enabled = YES;
    [cc.stopCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(YM_EVT_STOP, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.nextTrackCommand.enabled = YES;
    [cc.nextTrackCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(YM_EVT_NEXT, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.previousTrackCommand.enabled = YES;
    [cc.previousTrackCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(YM_EVT_PREVIOUS, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.changePlaybackPositionCommand.enabled = YES;
    [cc.changePlaybackPositionCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        if ([event isKindOfClass:[MPChangePlaybackPositionCommandEvent class]]) {
            MPChangePlaybackPositionCommandEvent *posEv = (MPChangePlaybackPositionCommandEvent *)event;
            int64_t posUs = (int64_t)(posEv.positionTime * 1000000.0);
            if (g_cb) g_cb(YM_EVT_SET_POSITION_US, posUs);
            return MPRemoteCommandHandlerStatusSuccess;
        }
        return MPRemoteCommandHandlerStatusCommandFailed;
    }];
}

void ym_macos_media_init(YmMediaCallback cb) {
    g_cb = cb;
    dispatch_async(dispatch_get_main_queue(), ^{
        register_commands_on_main();
    });
}

void ym_macos_media_update(
    int32_t status,
    const char *title_c,
    const char *artist_c,
    const char *album_c,
    const char *art_path_c,
    double duration_secs,
    double position_secs,
    bool can_next,
    bool can_prev
) {
    NSString *title = title_c ? [NSString stringWithUTF8String:title_c] : @"";
    NSString *artist = artist_c ? [NSString stringWithUTF8String:artist_c] : @"";
    NSString *album = album_c ? [NSString stringWithUTF8String:album_c] : @"";
    NSString *artPath = art_path_c ? [NSString stringWithUTF8String:art_path_c] : @"";

    dispatch_async(dispatch_get_main_queue(), ^{
        register_commands_on_main();

        MPRemoteCommandCenter *cc = [MPRemoteCommandCenter sharedCommandCenter];
        cc.nextTrackCommand.enabled = can_next ? YES : NO;
        cc.previousTrackCommand.enabled = can_prev ? YES : NO;

        MPNowPlayingInfoCenter *center = [MPNowPlayingInfoCenter defaultCenter];

        if (status == 0 || title.length == 0) {
            center.playbackState = MPNowPlayingPlaybackStateStopped;
            center.nowPlayingInfo = nil;
            return;
        }

        NSMutableDictionary *info = [NSMutableDictionary dictionary];
        info[MPMediaItemPropertyMediaType] = @(MPMediaTypeMusic);
        info[MPMediaItemPropertyTitle] = title;
        if (artist.length > 0) {
            info[MPMediaItemPropertyArtist] = artist;
        }
        if (album.length > 0) {
            info[MPMediaItemPropertyAlbumTitle] = album;
        }
        if (duration_secs > 0.0) {
            info[MPMediaItemPropertyPlaybackDuration] = @(duration_secs);
        }
        info[MPNowPlayingInfoPropertyElapsedPlaybackTime] = @(position_secs >= 0.0 ? position_secs : 0.0);
        info[MPNowPlayingInfoPropertyDefaultPlaybackRate] = @(1.0);
        info[MPNowPlayingInfoPropertyPlaybackRate] = @(status == 1 ? 1.0 : 0.0);

        if (artPath.length > 0) {
            if (![artPath isEqualToString:g_cachedArtPath]) {
                NSImage *img = [[NSImage alloc] initWithContentsOfFile:artPath];
                if (img && img.size.width > 0 && img.size.height > 0) {
                    CGSize sz = CGSizeMake(img.size.width, img.size.height);
                    g_cachedArtwork = [[MPMediaItemArtwork alloc] initWithBoundsSize:sz requestHandler:^NSImage * _Nonnull(CGSize size) {
                        (void)size;
                        return img;
                    }];
                    g_cachedArtPath = [artPath copy];
                } else {
                    g_cachedArtwork = nil;
                    g_cachedArtPath = nil;
                }
            }
            if (g_cachedArtwork != nil) {
                info[MPMediaItemPropertyArtwork] = g_cachedArtwork;
            }
        }

        center.nowPlayingInfo = info;
        center.playbackState = (status == 1)
            ? MPNowPlayingPlaybackStatePlaying
            : MPNowPlayingPlaybackStatePaused;
    });
}

void ym_macos_media_seeked(double position_secs) {
    dispatch_async(dispatch_get_main_queue(), ^{
        MPNowPlayingInfoCenter *center = [MPNowPlayingInfoCenter defaultCenter];
        NSDictionary *cur = center.nowPlayingInfo;
        if (cur != nil) {
            NSMutableDictionary *next = [cur mutableCopy];
            next[MPNowPlayingInfoPropertyElapsedPlaybackTime] = @(position_secs >= 0.0 ? position_secs : 0.0);
            center.nowPlayingInfo = next;
        }
    });
}
