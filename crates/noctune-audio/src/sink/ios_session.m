#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>

typedef void (*NoctuneIosAudioSessionCallback)(int32_t event_kind, uint32_t sample_rate);

enum {
    NOCTUNE_IOS_AUDIO_INTERRUPT_BEGAN = 1,
    NOCTUNE_IOS_AUDIO_INTERRUPT_RESUME = 2,
    NOCTUNE_IOS_AUDIO_INTERRUPT_ENDED = 3,
    NOCTUNE_IOS_AUDIO_ROUTE_UNPLUGGED = 4,
    NOCTUNE_IOS_AUDIO_ROUTE_CHANGED = 5,
    NOCTUNE_IOS_AUDIO_MEDIA_RESET = 6,
};

static NoctuneIosAudioSessionCallback g_audio_cb = NULL;
static id g_observer_holder = nil;

static uint32_t current_hw_sample_rate(void) {
    double sr = [[AVAudioSession sharedInstance] sampleRate];
    if (!isfinite(sr) || sr < 8000.0 || sr > 384000.0) {
        return 48000;
    }
    return (uint32_t)llround(sr);
}

static void configure_playback_category(void) {
    AVAudioSession *session = [AVAudioSession sharedInstance];
    NSError *err = nil;
    // CategoryPlayback keeps music playing with the mute switch on and when the screen locks.
    [session setCategory:AVAudioSessionCategoryPlayback
                    mode:AVAudioSessionModeDefault
                 options:0
                   error:&err];
    // Prefer Noctune's native 48 kHz DSP pipeline; if BT/AirPods mandates 44.1 kHz,
    // CpalOutput resamples transparently with rubato.
    [session setPreferredSampleRate:48000.0 error:nil];
    [session setPreferredIOBufferDuration:0.010 error:nil];
}

@interface NoctuneIosAudioObserver : NSObject
@end

@implementation NoctuneIosAudioObserver

- (void)onInterruption:(NSNotification *)note {
    NSDictionary *info = note.userInfo;
    NSNumber *typeNum = info[AVAudioSessionInterruptionTypeKey];
    if (!typeNum) return;
    AVAudioSessionInterruptionType type = (AVAudioSessionInterruptionType)typeNum.unsignedIntegerValue;
    if (type == AVAudioSessionInterruptionTypeBegan) {
        if (g_audio_cb) {
            g_audio_cb(NOCTUNE_IOS_AUDIO_INTERRUPT_BEGAN, current_hw_sample_rate());
        }
    } else if (type == AVAudioSessionInterruptionTypeEnded) {
        NSNumber *optNum = info[AVAudioSessionInterruptionOptionKey];
        AVAudioSessionInterruptionOptions opts =
            optNum ? (AVAudioSessionInterruptionOptions)optNum.unsignedIntegerValue : 0;
        BOOL shouldResume = (opts & AVAudioSessionInterruptionOptionShouldResume) != 0;
        if (g_audio_cb) {
            g_audio_cb(
                shouldResume ? NOCTUNE_IOS_AUDIO_INTERRUPT_RESUME : NOCTUNE_IOS_AUDIO_INTERRUPT_ENDED,
                current_hw_sample_rate()
            );
        }
    }
}

- (void)onRouteChange:(NSNotification *)note {
    NSDictionary *info = note.userInfo;
    NSNumber *reasonNum = info[AVAudioSessionRouteChangeReasonKey];
    if (!reasonNum) return;
    AVAudioSessionRouteChangeReason reason =
        (AVAudioSessionRouteChangeReason)reasonNum.unsignedIntegerValue;
    uint32_t sr = current_hw_sample_rate();
    if (reason == AVAudioSessionRouteChangeReasonOldDeviceUnavailable) {
        // Headphones / AirPods disconnected: pause playback immediately per iOS HIG.
        if (g_audio_cb) {
            g_audio_cb(NOCTUNE_IOS_AUDIO_ROUTE_UNPLUGGED, sr);
        }
    } else if (reason == AVAudioSessionRouteChangeReasonNewDeviceAvailable
               || reason == AVAudioSessionRouteChangeReasonCategoryChange
               || reason == AVAudioSessionRouteChangeReasonOverride
               || reason == AVAudioSessionRouteChangeReasonRouteConfigurationChange) {
        if (g_audio_cb) {
            g_audio_cb(NOCTUNE_IOS_AUDIO_ROUTE_CHANGED, sr);
        }
    }
}

- (void)onMediaServicesReset:(NSNotification *)note {
    (void)note;
    configure_playback_category();
    if (g_audio_cb) {
        g_audio_cb(NOCTUNE_IOS_AUDIO_MEDIA_RESET, current_hw_sample_rate());
    }
}

@end

void noctune_ios_audio_session_init(NoctuneIosAudioSessionCallback cb) {
    g_audio_cb = cb;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        configure_playback_category();
        NoctuneIosAudioObserver *obs = [[NoctuneIosAudioObserver alloc] init];
        g_observer_holder = obs;
        NSNotificationCenter *nc = [NSNotificationCenter defaultCenter];
        AVAudioSession *session = [AVAudioSession sharedInstance];
        [nc addObserver:obs
               selector:@selector(onInterruption:)
                   name:AVAudioSessionInterruptionNotification
                 object:session];
        [nc addObserver:obs
               selector:@selector(onRouteChange:)
                   name:AVAudioSessionRouteChangeNotification
                 object:session];
        [nc addObserver:obs
               selector:@selector(onMediaServicesReset:)
                   name:AVAudioSessionMediaServicesWereResetNotification
                 object:session];
    });
}

uint32_t noctune_ios_audio_session_activate(void) {
    configure_playback_category();
    AVAudioSession *session = [AVAudioSession sharedInstance];
    NSError *err = nil;
    if (![session setActive:YES error:&err]) {
        return 0;
    }
    return current_hw_sample_rate();
}

void noctune_ios_audio_session_deactivate(void) {
    AVAudioSession *session = [AVAudioSession sharedInstance];
    [session setActive:NO
           withOptions:AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation
                 error:nil];
}

uint32_t noctune_ios_audio_session_sample_rate(void) {
    return current_hw_sample_rate();
}
