#import <AVFoundation/AVFoundation.h>
#import <CoreFoundation/CoreFoundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>
#import <QuartzCore/QuartzCore.h>
#import <Security/Security.h>
#import <UIKit/UIKit.h>
#import <UserNotifications/UserNotifications.h>
#import <objc/runtime.h>
#include <dlfcn.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

// -----------------------------------------------------------------------------
// iOS 27+ UIScene Lifecycle Bridge for Makepad UIKit HAL
//
// iOS 27 SDK enforces UIScene adoption at launch (SIGTRAP in
// ___UIApplicationEvaluateRuntimeIssueForNoSceneLifecycleAdoption if
// UIApplicationSceneManifest is missing). Makepad creates a legacy UIWindow
// with HalViewController in application:didFinishLaunchingWithOptions: and
// expects UIApplicationDelegate lifecycle callbacks (active/resign/fg/bg/url).
// NoctuneSceneDelegate adopts UIWindowSceneDelegate, binds Makepad's UIWindow
// onto the connected UIWindowScene, and forwards all scene lifecycle events.
// -----------------------------------------------------------------------------

@class NoctuneSceneDelegate;

static __weak UIWindow *g_makepad_window = nil;
static __weak UIWindowScene *g_active_window_scene = nil;
static __weak NoctuneSceneDelegate *g_scene_delegate = nil;

@interface NoctuneSceneDelegate : UIResponder <UIWindowSceneDelegate>
@property (strong, nonatomic) UIWindow *window;
@end

static void noctune_attach_window_to_scene(UIWindow *win, UIWindowScene *ws) {
    if (!win || !ws) return;
    if (win.windowScene != ws) {
        win.windowScene = ws;
    }
    CGRect bounds = ws.coordinateSpace.bounds;
    if (!CGRectIsEmpty(bounds) && !CGRectEqualToRect(win.frame, bounds)) {
        win.frame = bounds;
    }
    if (g_scene_delegate && g_scene_delegate.window != win) {
        g_scene_delegate.window = win;
    }
    [win makeKeyAndVisible];
}

static void noctune_install_window_swizzle(void) {
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        Class cls = [UIWindow class];
        Method orig = class_getInstanceMethod(cls, @selector(setRootViewController:));
        Method swiz = class_getInstanceMethod(cls, @selector(noctune_setRootViewController:));
        if (orig && swiz) {
            method_exchangeImplementations(orig, swiz);
        }
    });
}

@implementation UIWindow (NoctuneSceneBridge)

+ (void)load {
    noctune_install_window_swizzle();
}

- (void)noctune_setRootViewController:(UIViewController *)rootViewController {
    [self noctune_setRootViewController:rootViewController];
    if (rootViewController != nil) {
        NSString *clsName = NSStringFromClass([rootViewController class]);
        if ([clsName isEqualToString:@"HalViewController"]) {
            g_makepad_window = self;
            if (g_active_window_scene != nil) {
                noctune_attach_window_to_scene(self, g_active_window_scene);
            }
        }
    }
}

@end

@implementation NoctuneSceneDelegate

- (void)scene:(UIScene *)scene
willConnectToSession:(UISceneSession *)session
      options:(UISceneConnectionOptions *)connectionOptions {
    (void)session;
    if (![scene isKindOfClass:[UIWindowScene class]]) return;
    UIWindowScene *ws = (UIWindowScene *)scene;
    g_active_window_scene = ws;
    g_scene_delegate = self;

    if (g_makepad_window != nil) {
        noctune_attach_window_to_scene(g_makepad_window, ws);
    }

    if (connectionOptions.URLContexts.count > 0) {
        [self scene:scene openURLContexts:connectionOptions.URLContexts];
    }
}

- (void)sceneWillEnterForeground:(UIScene *)scene {
    if ([scene isKindOfClass:[UIWindowScene class]]) {
        UIWindowScene *ws = (UIWindowScene *)scene;
        g_active_window_scene = ws;
        if (g_makepad_window != nil) {
            noctune_attach_window_to_scene(g_makepad_window, ws);
        }
    }
    UIApplication *app = [UIApplication sharedApplication];
    id<UIApplicationDelegate> del = app.delegate;
    if ([del respondsToSelector:@selector(applicationWillEnterForeground:)]) {
        [del applicationWillEnterForeground:app];
    }
}

- (void)sceneDidBecomeActive:(UIScene *)scene {
    if ([scene isKindOfClass:[UIWindowScene class]]) {
        UIWindowScene *ws = (UIWindowScene *)scene;
        g_active_window_scene = ws;
        if (g_makepad_window != nil) {
            noctune_attach_window_to_scene(g_makepad_window, ws);
            if (g_makepad_window.rootViewController) {
                [g_makepad_window.rootViewController viewSafeAreaInsetsDidChange];
            }
        }
    }
    UIApplication *app = [UIApplication sharedApplication];
    id<UIApplicationDelegate> del = app.delegate;
    if ([del respondsToSelector:@selector(applicationDidBecomeActive:)]) {
        [del applicationDidBecomeActive:app];
    }
}

- (void)sceneWillResignActive:(UIScene *)scene {
    (void)scene;
    UIApplication *app = [UIApplication sharedApplication];
    id<UIApplicationDelegate> del = app.delegate;
    if ([del respondsToSelector:@selector(applicationWillResignActive:)]) {
        [del applicationWillResignActive:app];
    }
}

- (void)sceneDidEnterBackground:(UIScene *)scene {
    (void)scene;
    UIApplication *app = [UIApplication sharedApplication];
    id<UIApplicationDelegate> del = app.delegate;
    if ([del respondsToSelector:@selector(applicationDidEnterBackground:)]) {
        [del applicationDidEnterBackground:app];
    }
}

static BOOL noctune_try_handle_la_url(NSURL *url);

- (void)scene:(UIScene *)scene openURLContexts:(NSSet<UIOpenURLContext *> *)URLContexts {
    (void)scene;
    UIApplication *app = [UIApplication sharedApplication];
    id<UIApplicationDelegate> del = app.delegate;
    for (UIOpenURLContext *ctx in URLContexts) {
        if (!ctx.URL) continue;
        if (noctune_try_handle_la_url(ctx.URL)) {
            continue;
        }
        if ([del respondsToSelector:@selector(application:openURL:options:)]) {
            [del application:app openURL:ctx.URL options:@{}];
        }
    }
}

- (void)windowScene:(UIWindowScene *)windowScene
didUpdateCoordinateSpace:(id<UICoordinateSpace>)previousCoordinateSpace
interfaceOrientation:(UIInterfaceOrientation)previousInterfaceOrientation
    traitCollection:(UITraitCollection *)previousTraitCollection {
    (void)previousCoordinateSpace;
    (void)previousInterfaceOrientation;
    (void)previousTraitCollection;
    if (g_makepad_window != nil && g_makepad_window.windowScene == windowScene) {
        CGRect bounds = windowScene.coordinateSpace.bounds;
        if (!CGRectIsEmpty(bounds)) {
            g_makepad_window.frame = bounds;
        }
        if (g_makepad_window.rootViewController) {
            [g_makepad_window.rootViewController viewSafeAreaInsetsDidChange];
        }
    }
}

@end

// Keep NoctuneSceneDelegate & UIWindow swizzle alive under -Wl,-dead_strip
__attribute__((constructor, used))
static void noctune_retain_scene_delegate_class(void) {
    (void)[NoctuneSceneDelegate class];
    noctune_install_window_swizzle();
}

typedef void (*NoctuneIosPermCallback)(const char *permission, bool granted);
typedef void (*NoctuneIosNotifStatusCallback)(int32_t status);
typedef bool (*NoctuneIosValidateQrCallback)(const char *payload);
typedef void (*NoctuneIosScannedQrCallback)(const char *payload);
typedef void (*NoctuneIosVoidCallback)(void);

static UIViewController *noctune_top_view_controller(void) {
    UIWindow *targetWindow = nil;
    for (UIScene *scene in [UIApplication sharedApplication].connectedScenes) {
        if (![scene isKindOfClass:[UIWindowScene class]]) continue;
        UIWindowScene *ws = (UIWindowScene *)scene;
        for (UIWindow *win in ws.windows) {
            if (win.isKeyWindow && !win.hidden) {
                targetWindow = win;
                break;
            }
            if (!targetWindow && !win.hidden) {
                targetWindow = win;
            }
        }
        if (targetWindow && ws.activationState == UISceneActivationStateForegroundActive) {
            break;
        }
    }
    UIViewController *vc = targetWindow.rootViewController;
    while (vc.presentedViewController && !vc.presentedViewController.isBeingDismissed) {
        vc = vc.presentedViewController;
    }
    return vc;
}

void noctune_ios_open_url(const char *url_c) {
    if (!url_c || url_c[0] == '\0') return;
    NSString *urlStr = [NSString stringWithUTF8String:url_c];
    if (!urlStr || urlStr.length == 0) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        NSURL *url = [NSURL URLWithString:urlStr];
        if (!url) return;
        [[UIApplication sharedApplication] openURL:url options:@{} completionHandler:nil];
    });
}

void noctune_ios_open_app_settings(bool notifications_only) {
    dispatch_async(dispatch_get_main_queue(), ^{
        NSString *target = UIApplicationOpenSettingsURLString;
        if (notifications_only) {
            // Avoid `@available(iOS 16.0, *)` which pulls `___isPlatformVersionAtLeast` from
            // libclang_rt (omitted under rustc's `-nodefaultlibs` iOS link invocation).
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunguarded-availability-new"
            if (&UIApplicationOpenNotificationSettingsURLString != NULL
                && UIApplicationOpenNotificationSettingsURLString != nil) {
                target = UIApplicationOpenNotificationSettingsURLString;
            }
#pragma clang diagnostic pop
        }
        NSURL *url = [NSURL URLWithString:target];
        if (url) {
            [[UIApplication sharedApplication] openURL:url options:@{} completionHandler:nil];
        }
    });
}

char *noctune_ios_read_clipboard(void) {
    __block NSString *text = nil;
    void (^readBlock)(void) = ^{
        text = [[UIPasteboard generalPasteboard].string copy];
    };
    if ([NSThread isMainThread]) {
        readBlock();
    } else {
        dispatch_sync(dispatch_get_main_queue(), readBlock);
    }
    if (!text || text.length == 0) {
        return NULL;
    }
    const char *utf8 = [text UTF8String];
    if (!utf8 || utf8[0] == '\0') {
        return NULL;
    }
    return strdup(utf8);
}

void noctune_ios_free_string(char *ptr) {
    if (ptr) {
        free(ptr);
    }
}

int32_t noctune_ios_camera_permission_status(void) {
    AVAuthorizationStatus st = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo];
    if (st == AVAuthorizationStatusAuthorized) return 1;
    if (st == AVAuthorizationStatusNotDetermined) return 0;
    return -1;
}

void noctune_ios_request_camera_permission(NoctuneIosPermCallback cb, bool open_settings_if_denied) {
    AVAuthorizationStatus st = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo];
    if (st == AVAuthorizationStatusAuthorized) {
        if (cb) cb("camera", true);
        return;
    }
    if (st == AVAuthorizationStatusNotDetermined) {
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL granted) {
            if (cb) cb("camera", granted ? true : false);
        }];
        return;
    }
    if (cb) cb("camera", false);
    if (open_settings_if_denied) {
        noctune_ios_open_app_settings(false);
    }
}

void noctune_ios_refresh_notification_permission(NoctuneIosNotifStatusCallback cb) {
    if (!cb) return;
    [[UNUserNotificationCenter currentNotificationCenter]
        getNotificationSettingsWithCompletionHandler:^(UNNotificationSettings *settings) {
            int32_t out = -1;
            switch (settings.authorizationStatus) {
                case UNAuthorizationStatusAuthorized:
                case UNAuthorizationStatusProvisional:
                case UNAuthorizationStatusEphemeral:
                    out = 1;
                    break;
                case UNAuthorizationStatusNotDetermined:
                    out = 0;
                    break;
                case UNAuthorizationStatusDenied:
                default:
                    out = -1;
                    break;
            }
            cb(out);
        }];
}

void noctune_ios_request_notification_permission(NoctuneIosPermCallback cb, bool open_settings_if_denied) {
    UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
    [center getNotificationSettingsWithCompletionHandler:^(UNNotificationSettings *settings) {
        UNAuthorizationStatus st = settings.authorizationStatus;
        if (st == UNAuthorizationStatusAuthorized
            || st == UNAuthorizationStatusProvisional
            || st == UNAuthorizationStatusEphemeral) {
            if (cb) cb("notifications", true);
            return;
        }
        if (st == UNAuthorizationStatusNotDetermined) {
            UNAuthorizationOptions opts =
                UNAuthorizationOptionAlert | UNAuthorizationOptionSound | UNAuthorizationOptionBadge;
            [center requestAuthorizationWithOptions:opts completionHandler:^(BOOL granted, NSError *error) {
                (void)error;
                if (cb) cb("notifications", granted ? true : false);
            }];
            return;
        }
        if (cb) cb("notifications", false);
        if (open_settings_if_denied) {
            noctune_ios_open_app_settings(true);
        }
    }];
}

static NoctuneIosVoidCallback g_mem_warning_cb = NULL;
static id g_mem_warning_observer = nil;

void noctune_ios_register_memory_warning(NoctuneIosVoidCallback cb) {
    (void)[NoctuneSceneDelegate class];
    noctune_install_window_swizzle();
    g_mem_warning_cb = cb;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        g_mem_warning_observer = [[NSNotificationCenter defaultCenter]
            addObserverForName:UIApplicationDidReceiveMemoryWarningNotification
                        object:nil
                         queue:nil
                    usingBlock:^(NSNotification *note) {
                        (void)note;
                        if (g_mem_warning_cb) {
                            g_mem_warning_cb();
                        }
                    }];
    });
}

// -----------------------------------------------------------------------------
// Native Fullscreen Hardware QR Scanner (AVCaptureSession + AVCaptureMetadataOutput)
// Styled in Noctune Monolith OLED (#08080A + Ivory #F3EFE8 + Amber #FF6B2C)
// -----------------------------------------------------------------------------

@interface NoctuneIosQrOverlayView : UIView
@end

@implementation NoctuneIosQrOverlayView

- (instancetype)initWithFrame:(CGRect)frame {
    self = [super initWithFrame:frame];
    if (self) {
        self.opaque = NO;
        self.backgroundColor = [UIColor clearColor];
        self.userInteractionEnabled = NO;
    }
    return self;
}

- (CGRect)scanRect {
    CGFloat w = self.bounds.size.width;
    CGFloat h = self.bounds.size.height;
    CGFloat side = fmin(264.0, fmin(w, h) - 64.0);
    if (side < 140.0) side = 140.0;
    return CGRectMake(floor((w - side) * 0.5), floor((h - side) * 0.5) - 12.0, side, side);
}

- (void)drawRect:(CGRect)rect {
    (void)rect;
    CGContextRef ctx = UIGraphicsGetCurrentContext();
    if (!ctx) return;

    CGRect box = [self scanRect];
    CGFloat cornerR = 18.0;

    // Dimmed OLED scrim with rounded transparent cutout
    UIBezierPath *scrim = [UIBezierPath bezierPathWithRect:self.bounds];
    UIBezierPath *hole = [UIBezierPath bezierPathWithRoundedRect:box cornerRadius:cornerR];
    [scrim appendPath:hole];
    scrim.usesEvenOddFillRule = YES;
    [[UIColor colorWithRed:0.031 green:0.031 blue:0.039 alpha:0.62] setFill];
    [scrim fill];

    // Subtle hairline border around scan window
    [[UIColor colorWithWhite:1.0 alpha:0.16] setStroke];
    hole.lineWidth = 1.0;
    [hole stroke];

    // Crisp Noctune Analog Amber (#FF6B2C) corner brackets
    UIColor *amber = [UIColor colorWithRed:1.0 green:0.42 blue:0.173 alpha:1.0];
    [amber setStroke];
    CGFloat len = 28.0;
    CGFloat x0 = CGRectGetMinX(box);
    CGFloat y0 = CGRectGetMinY(box);
    CGFloat x1 = CGRectGetMaxX(box);
    CGFloat y1 = CGRectGetMaxY(box);

    UIBezierPath *brackets = [UIBezierPath bezierPath];
    brackets.lineWidth = 3.5;
    brackets.lineCapStyle = kCGLineCapRound;
    brackets.lineJoinStyle = kCGLineJoinRound;

    // Top-left
    [brackets moveToPoint:CGPointMake(x0, y0 + len)];
    [brackets addLineToPoint:CGPointMake(x0, y0 + cornerR)];
    [brackets addArcWithCenter:CGPointMake(x0 + cornerR, y0 + cornerR)
                        radius:cornerR
                    startAngle:(CGFloat)M_PI
                      endAngle:(CGFloat)(1.5 * M_PI)
                     clockwise:YES];
    [brackets addLineToPoint:CGPointMake(x0 + len, y0)];

    // Top-right
    [brackets moveToPoint:CGPointMake(x1 - len, y0)];
    [brackets addLineToPoint:CGPointMake(x1 - cornerR, y0)];
    [brackets addArcWithCenter:CGPointMake(x1 - cornerR, y0 + cornerR)
                        radius:cornerR
                    startAngle:(CGFloat)(1.5 * M_PI)
                      endAngle:0.0
                     clockwise:YES];
    [brackets addLineToPoint:CGPointMake(x1, y0 + len)];

    // Bottom-right
    [brackets moveToPoint:CGPointMake(x1, y1 - len)];
    [brackets addLineToPoint:CGPointMake(x1, y1 - cornerR)];
    [brackets addArcWithCenter:CGPointMake(x1 - cornerR, y1 - cornerR)
                        radius:cornerR
                    startAngle:0.0
                      endAngle:(CGFloat)(0.5 * M_PI)
                     clockwise:YES];
    [brackets addLineToPoint:CGPointMake(x1 - len, y1)];

    // Bottom-left
    [brackets moveToPoint:CGPointMake(x0 + len, y1)];
    [brackets addLineToPoint:CGPointMake(x0 + cornerR, y1)];
    [brackets addArcWithCenter:CGPointMake(x0 + cornerR, y1 - cornerR)
                        radius:cornerR
                    startAngle:(CGFloat)(0.5 * M_PI)
                      endAngle:(CGFloat)M_PI
                     clockwise:YES];
    [brackets addLineToPoint:CGPointMake(x0, y1 - len)];

    [brackets stroke];
}

@end

@interface NoctuneIosQrScannerController : UIViewController <AVCaptureMetadataOutputObjectsDelegate>
@property (nonatomic, assign) NoctuneIosValidateQrCallback validateCb;
@property (nonatomic, assign) NoctuneIosScannedQrCallback scannedCb;
@property (nonatomic, assign) NoctuneIosPermCallback permCb;
@property (nonatomic, strong) AVCaptureSession *session;
@property (nonatomic, strong) AVCaptureVideoPreviewLayer *previewLayer;
@property (nonatomic, strong) AVCaptureDevice *videoDevice;
@property (nonatomic, strong) dispatch_queue_t sessionQueue;
@property (nonatomic, strong) NoctuneIosQrOverlayView *overlayView;
@property (nonatomic, strong) UIButton *torchBtn;
@property (nonatomic, strong) UILabel *hintLabel;
@property (nonatomic, strong) UIStackView *deniedStack;
@property (nonatomic, strong) UILabel *deniedLabel;
@property (nonatomic, assign) BOOL handled;
@property (nonatomic, assign) BOOL torchOn;
@end

@implementation NoctuneIosQrScannerController

- (UIStatusBarStyle)preferredStatusBarStyle {
    return UIStatusBarStyleLightContent;
}

- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = [UIColor colorWithRed:0.031 green:0.031 blue:0.039 alpha:1.0];
    self.sessionQueue = dispatch_queue_create("ru.nexys.noctune.qr.session", DISPATCH_QUEUE_SERIAL);

    self.overlayView = [[NoctuneIosQrOverlayView alloc] initWithFrame:self.view.bounds];
    self.overlayView.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    [self.view addSubview:self.overlayView];

    UIColor *ivory = [UIColor colorWithRed:0.953 green:0.937 blue:0.910 alpha:1.0];
    UIColor *pillBg = [UIColor colorWithRed:0.094 green:0.094 blue:0.110 alpha:0.86];

    // Close button
    UIButton *closeBtn = [UIButton buttonWithType:UIButtonTypeSystem];
    closeBtn.translatesAutoresizingMaskIntoConstraints = NO;
    [closeBtn setTitle:@"Закрыть" forState:UIControlStateNormal];
    [closeBtn setTitleColor:ivory forState:UIControlStateNormal];
    closeBtn.titleLabel.font = [UIFont systemFontOfSize:14.0 weight:UIFontWeightSemibold];
    closeBtn.backgroundColor = pillBg;
    closeBtn.layer.cornerRadius = 18.0;
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    closeBtn.contentEdgeInsets = UIEdgeInsetsMake(8, 14, 8, 14);
#pragma clang diagnostic pop
    [closeBtn addTarget:self action:@selector(onCloseTap) forControlEvents:UIControlEventTouchUpInside];
    [self.view addSubview:closeBtn];

    // Title
    UILabel *titleLabel = [[UILabel alloc] init];
    titleLabel.translatesAutoresizingMaskIntoConstraints = NO;
    titleLabel.text = @"Сканер QR";
    titleLabel.textColor = ivory;
    titleLabel.font = [UIFont systemFontOfSize:17.0 weight:UIFontWeightSemibold];
    titleLabel.textAlignment = NSTextAlignmentCenter;
    [self.view addSubview:titleLabel];

    // Torch toggle button (shown only if rear camera supports torch)
    self.torchBtn = [UIButton buttonWithType:UIButtonTypeSystem];
    self.torchBtn.translatesAutoresizingMaskIntoConstraints = NO;
    [self.torchBtn setTitle:@"Свет" forState:UIControlStateNormal];
    [self.torchBtn setTitleColor:ivory forState:UIControlStateNormal];
    self.torchBtn.titleLabel.font = [UIFont systemFontOfSize:14.0 weight:UIFontWeightSemibold];
    self.torchBtn.backgroundColor = pillBg;
    self.torchBtn.layer.cornerRadius = 18.0;
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    self.torchBtn.contentEdgeInsets = UIEdgeInsetsMake(8, 14, 8, 14);
#pragma clang diagnostic pop
    self.torchBtn.hidden = YES;
    [self.torchBtn addTarget:self action:@selector(onTorchTap) forControlEvents:UIControlEventTouchUpInside];
    [self.view addSubview:self.torchBtn];

    // Bottom hint label
    self.hintLabel = [[UILabel alloc] init];
    self.hintLabel.translatesAutoresizingMaskIntoConstraints = NO;
    self.hintLabel.text = @"Наведите камеру на QR-код Connect, синхронизации или Noctune Jam";
    self.hintLabel.textColor = ivory;
    self.hintLabel.font = [UIFont systemFontOfSize:14.0 weight:UIFontWeightMedium];
    self.hintLabel.textAlignment = NSTextAlignmentCenter;
    self.hintLabel.numberOfLines = 2;
    [self.view addSubview:self.hintLabel];

    // Permission denied / unavailable state
    self.deniedLabel = [[UILabel alloc] init];
    self.deniedLabel.text = @"Разрешите доступ к камере в Настройках iOS, чтобы сканировать QR-коды.";
    self.deniedLabel.textColor = ivory;
    self.deniedLabel.font = [UIFont systemFontOfSize:15.0 weight:UIFontWeightMedium];
    self.deniedLabel.textAlignment = NSTextAlignmentCenter;
    self.deniedLabel.numberOfLines = 0;

    UIButton *settingsBtn = [UIButton buttonWithType:UIButtonTypeSystem];
    [settingsBtn setTitle:@"Открыть Настройки" forState:UIControlStateNormal];
    [settingsBtn setTitleColor:[UIColor colorWithRed:0.031 green:0.031 blue:0.039 alpha:1.0]
                      forState:UIControlStateNormal];
    settingsBtn.titleLabel.font = [UIFont systemFontOfSize:15.0 weight:UIFontWeightSemibold];
    settingsBtn.backgroundColor = ivory;
    settingsBtn.layer.cornerRadius = 22.0;
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    settingsBtn.contentEdgeInsets = UIEdgeInsetsMake(12, 24, 12, 24);
#pragma clang diagnostic pop
    [settingsBtn addTarget:self action:@selector(onOpenSettingsTap) forControlEvents:UIControlEventTouchUpInside];

    self.deniedStack = [[UIStackView alloc] initWithArrangedSubviews:@[self.deniedLabel, settingsBtn]];
    self.deniedStack.translatesAutoresizingMaskIntoConstraints = NO;
    self.deniedStack.axis = UILayoutConstraintAxisVertical;
    self.deniedStack.alignment = UIStackViewAlignmentCenter;
    self.deniedStack.spacing = 16.0;
    self.deniedStack.hidden = YES;
    [self.view addSubview:self.deniedStack];

    UILayoutGuide *safe = self.view.safeAreaLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [closeBtn.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor constant:16.0],
        [closeBtn.topAnchor constraintEqualToAnchor:safe.topAnchor constant:12.0],
        [closeBtn.heightAnchor constraintGreaterThanOrEqualToConstant:36.0],

        [titleLabel.centerXAnchor constraintEqualToAnchor:safe.centerXAnchor],
        [titleLabel.centerYAnchor constraintEqualToAnchor:closeBtn.centerYAnchor],

        [self.torchBtn.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor constant:-16.0],
        [self.torchBtn.centerYAnchor constraintEqualToAnchor:closeBtn.centerYAnchor],
        [self.torchBtn.heightAnchor constraintGreaterThanOrEqualToConstant:36.0],

        [self.hintLabel.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor constant:24.0],
        [self.hintLabel.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor constant:-24.0],
        [self.hintLabel.bottomAnchor constraintEqualToAnchor:safe.bottomAnchor constant:-28.0],

        [self.deniedStack.centerXAnchor constraintEqualToAnchor:safe.centerXAnchor],
        [self.deniedStack.centerYAnchor constraintEqualToAnchor:safe.centerYAnchor],
        [self.deniedStack.leadingAnchor constraintGreaterThanOrEqualToAnchor:safe.leadingAnchor constant:32.0],
        [self.deniedStack.trailingAnchor constraintLessThanOrEqualToAnchor:safe.trailingAnchor constant:-32.0],
    ]];

    [self checkPermissionAndStart];
}

- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    if (self.previewLayer) {
        self.previewLayer.frame = self.view.bounds;
    }
    [self.overlayView setNeedsDisplay];
}

- (void)viewWillDisappear:(BOOL)animated {
    [super viewWillDisappear:animated];
    [self stopSessionAndTorch];
}

- (void)checkPermissionAndStart {
    AVAuthorizationStatus st = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo];
    if (st == AVAuthorizationStatusAuthorized) {
        [self startCaptureSession];
    } else if (st == AVAuthorizationStatusNotDetermined) {
        __weak typeof(self) weakSelf = self;
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL granted) {
            dispatch_async(dispatch_get_main_queue(), ^{
                __strong typeof(weakSelf) strongSelf = weakSelf;
                if (!strongSelf) return;
                if (strongSelf.permCb) {
                    strongSelf.permCb("camera", granted ? true : false);
                }
                if (granted) {
                    [strongSelf startCaptureSession];
                } else {
                    [strongSelf showDeniedState:@"Доступ к камере отклонён. Разрешите его в Настройках iOS."];
                }
            });
        }];
    } else {
        if (self.permCb) {
            self.permCb("camera", false);
        }
        [self showDeniedState:@"Разрешите доступ к камере в Настройках iOS, чтобы сканировать QR-коды."];
    }
}

- (void)showDeniedState:(NSString *)message {
    self.overlayView.hidden = YES;
    self.hintLabel.hidden = YES;
    self.torchBtn.hidden = YES;
    self.deniedLabel.text = message;
    self.deniedStack.hidden = NO;
}

- (void)startCaptureSession {
    __weak typeof(self) weakSelf = self;
    dispatch_async(self.sessionQueue, ^{
        __strong typeof(weakSelf) strongSelf = weakSelf;
        if (!strongSelf) return;

        AVCaptureDevice *device = [AVCaptureDevice defaultDeviceWithMediaType:AVMediaTypeVideo];
        if (!device) {
            dispatch_async(dispatch_get_main_queue(), ^{
                [strongSelf showDeniedState:@"Камера недоступна на этом устройстве."];
            });
            return;
        }

        NSError *err = nil;
        AVCaptureDeviceInput *input = [AVCaptureDeviceInput deviceInputWithDevice:device error:&err];
        if (!input || err) {
            dispatch_async(dispatch_get_main_queue(), ^{
                [strongSelf showDeniedState:@"Не удалось инициализировать камеру."];
            });
            return;
        }

        AVCaptureSession *session = [[AVCaptureSession alloc] init];
        session.sessionPreset = AVCaptureSessionPresetHigh;
        if ([session canAddInput:input]) {
            [session addInput:input];
        }

        AVCaptureMetadataOutput *output = [[AVCaptureMetadataOutput alloc] init];
        if ([session canAddOutput:output]) {
            [session addOutput:output];
            [output setMetadataObjectsDelegate:strongSelf queue:strongSelf.sessionQueue];
            if ([output.availableMetadataObjectTypes containsObject:AVMetadataObjectTypeQRCode]) {
                output.metadataObjectTypes = @[AVMetadataObjectTypeQRCode];
            }
        }

        strongSelf.videoDevice = device;
        strongSelf.session = session;

        dispatch_async(dispatch_get_main_queue(), ^{
            AVCaptureVideoPreviewLayer *layer = [AVCaptureVideoPreviewLayer layerWithSession:session];
            layer.videoGravity = AVLayerVideoGravityResizeAspectFill;
            layer.frame = strongSelf.view.bounds;
            [strongSelf.view.layer insertSublayer:layer atIndex:0];
            strongSelf.previewLayer = layer;
            strongSelf.torchBtn.hidden = !device.hasTorch;
        });

        [session startRunning];
    });
}

- (void)stopSessionAndTorch {
    AVCaptureDevice *dev = self.videoDevice;
    AVCaptureSession *sess = self.session;
    self.torchOn = NO;
    dispatch_async(self.sessionQueue, ^{
        if (dev && dev.hasTorch && dev.torchMode != AVCaptureTorchModeOff) {
            if ([dev lockForConfiguration:nil]) {
                dev.torchMode = AVCaptureTorchModeOff;
                [dev unlockForConfiguration];
            }
        }
        if (sess && sess.isRunning) {
            [sess stopRunning];
        }
    });
}

- (void)onCloseTap {
    [self stopSessionAndTorch];
    [self dismissViewControllerAnimated:YES completion:nil];
}

- (void)onOpenSettingsTap {
    noctune_ios_open_app_settings(false);
}

- (void)onTorchTap {
    AVCaptureDevice *dev = self.videoDevice;
    if (!dev || !dev.hasTorch) return;
    BOOL next = !self.torchOn;
    self.torchOn = next;
    UIColor *ivory = [UIColor colorWithRed:0.953 green:0.937 blue:0.910 alpha:1.0];
    UIColor *amber = [UIColor colorWithRed:1.0 green:0.42 blue:0.173 alpha:1.0];
    [self.torchBtn setTitleColor:(next ? amber : ivory) forState:UIControlStateNormal];

    dispatch_async(self.sessionQueue, ^{
        if ([dev lockForConfiguration:nil]) {
            if (next && [dev isTorchModeSupported:AVCaptureTorchModeOn]) {
                dev.torchMode = AVCaptureTorchModeOn;
            } else if ([dev isTorchModeSupported:AVCaptureTorchModeOff]) {
                dev.torchMode = AVCaptureTorchModeOff;
            }
            [dev unlockForConfiguration];
        }
    });
}

- (void)captureOutput:(AVCaptureOutput *)output
didOutputMetadataObjects:(NSArray<__kindof AVMetadataObject *> *)metadataObjects
       fromConnection:(AVCaptureConnection *)connection {
    (void)output;
    (void)connection;
    if (self.handled) return;

    for (AVMetadataObject *obj in metadataObjects) {
        if (![obj isKindOfClass:[AVMetadataMachineReadableCodeObject class]]) continue;
        AVMetadataMachineReadableCodeObject *code = (AVMetadataMachineReadableCodeObject *)obj;
        NSString *raw = code.stringValue;
        if (!raw || raw.length == 0) continue;
        const char *utf8 = [raw UTF8String];
        if (!utf8 || utf8[0] == '\0') continue;

        BOOL valid = (self.validateCb == NULL) ? YES : (self.validateCb(utf8) ? YES : NO);
        if (!valid) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (!self.handled) {
                    self.hintLabel.text = @"Это не QR-код Noctune Connect, Sync или Jam";
                    self.hintLabel.textColor = [UIColor colorWithRed:1.0 green:0.42 blue:0.173 alpha:1.0];
                }
            });
            continue;
        }

        self.handled = YES;
        NSString *captured = [raw copy];
        [self stopSessionAndTorch];
        dispatch_async(dispatch_get_main_queue(), ^{
            UINotificationFeedbackGenerator *haptic = [[UINotificationFeedbackGenerator alloc] init];
            [haptic notificationOccurred:UINotificationFeedbackTypeSuccess];
            NoctuneIosScannedQrCallback cb = self.scannedCb;
            [self dismissViewControllerAnimated:YES completion:^{
                if (cb) {
                    const char *s = [captured UTF8String];
                    if (s) cb(s);
                }
            }];
        });
        break;
    }
}

@end

bool noctune_ios_open_qr_scanner(
    NoctuneIosValidateQrCallback validate_cb,
    NoctuneIosScannedQrCallback scanned_cb,
    NoctuneIosPermCallback perm_cb
) {
    dispatch_async(dispatch_get_main_queue(), ^{
        UIViewController *presenter = noctune_top_view_controller();
        if (!presenter) return;
        if ([presenter isKindOfClass:[NoctuneIosQrScannerController class]]) return;
        NoctuneIosQrScannerController *scanner = [[NoctuneIosQrScannerController alloc] init];
        scanner.validateCb = validate_cb;
        scanner.scannedCb = scanned_cb;
        scanner.permCb = perm_cb;
        scanner.modalPresentationStyle = UIModalPresentationFullScreen;
        [presenter presentViewController:scanner animated:YES completion:nil];
    });
    return true;
}

// -----------------------------------------------------------------------------
// iOS Live Activities & Dynamic Island Bridge
//
// Dynamically loads NoctuneLiveActivityHost.framework (when built via Xcode on
// macOS) without any `@available(...)` checks so Linux `-nodefaultlibs` links
// cleanly. Supports:
// - iOS 17+ zero-App-Group interactive LiveActivityIntent callbacks
// - Darwin notification fallback for cross-process intent execution
// - `noctune://` deep-links (player / lyrics / iOS 16 fallback buttons)
// - Optional App Group cover JPEG downscaling (<=180x180, newest 3 kept)
// -----------------------------------------------------------------------------

typedef void (*NoctuneIosLaActionCallback)(int32_t action);
typedef void (*NoctuneLaHostInitFn)(NoctuneIosLaActionCallback cb);
typedef bool (*NoctuneLaHostSupportedFn)(void);
typedef void (*NoctuneLaHostUpdateFn)(const char *json_utf8);
typedef void (*NoctuneLaHostEndFn)(bool immediate);

static NoctuneIosLaActionCallback g_la_action_cb = NULL;
static int32_t g_pending_la_action = 0;
static void *g_la_host_handle = NULL;
static NoctuneLaHostInitFn g_la_host_init = NULL;
static NoctuneLaHostSupportedFn g_la_host_is_supported = NULL;
static NoctuneLaHostUpdateFn g_la_host_update = NULL;
static NoctuneLaHostEndFn g_la_host_end = NULL;
static BOOL g_la_darwin_registered = NO;

static void noctune_dispatch_la_action(int32_t action) {
    if (action <= 0) return;
    NoctuneIosLaActionCallback cb = g_la_action_cb;
    if (cb != NULL) {
        cb(action);
    } else {
        g_pending_la_action = action;
    }
}

static void noctune_on_la_darwin_notification(
    CFNotificationCenterRef center,
    void *observer,
    CFNotificationName name,
    const void *object,
    CFDictionaryRef userInfo
) {
    (void)center;
    (void)observer;
    (void)object;
    (void)userInfo;
    if (!name) return;
    NSString *str = (__bridge NSString *)name;
    if ([str hasSuffix:@".la.play_pause"]) {
        noctune_dispatch_la_action(1);
    } else if ([str hasSuffix:@".la.next"]) {
        noctune_dispatch_la_action(2);
    } else if ([str hasSuffix:@".la.prev"]) {
        noctune_dispatch_la_action(3);
    } else if ([str hasSuffix:@".la.like"]) {
        noctune_dispatch_la_action(4);
    }
}

static void noctune_register_la_darwin_observers(void) {
    if (g_la_darwin_registered) return;
    g_la_darwin_registered = YES;
    NSString *bid = [[NSBundle mainBundle] bundleIdentifier];
    if (!bid || bid.length == 0) bid = @"ru.nexys.noctune";
    CFNotificationCenterRef center = CFNotificationCenterGetDarwinNotifyCenter();
    if (!center) return;
    NSArray<NSString *> *suffixes = @[@"play_pause", @"next", @"prev", @"like"];
    for (NSString *suf in suffixes) {
        NSString *full = [NSString stringWithFormat:@"%@.la.%@", bid, suf];
        CFNotificationCenterAddObserver(
            center,
            NULL,
            noctune_on_la_darwin_notification,
            (__bridge CFStringRef)full,
            NULL,
            CFNotificationSuspensionBehaviorDeliverImmediately
        );
    }
}

static BOOL noctune_try_handle_la_url(NSURL *url) {
    if (!url || !url.scheme || ![url.scheme.lowercaseString isEqualToString:@"noctune"]) {
        return NO;
    }
    NSString *host = url.host ? url.host.lowercaseString : @"";
    NSString *path = url.path ? url.path.lowercaseString : @"";
    if ([host isEqualToString:@"la"]) {
        if ([path isEqualToString:@"/play_pause"]) {
            noctune_dispatch_la_action(1);
            return YES;
        }
        if ([path isEqualToString:@"/next"]) {
            noctune_dispatch_la_action(2);
            return YES;
        }
        if ([path isEqualToString:@"/prev"]) {
            noctune_dispatch_la_action(3);
            return YES;
        }
        if ([path isEqualToString:@"/like"]) {
            noctune_dispatch_la_action(4);
            return YES;
        }
    } else if ([host isEqualToString:@"player"]) {
        noctune_dispatch_la_action(5);
        return YES;
    } else if ([host isEqualToString:@"lyrics"]) {
        noctune_dispatch_la_action(6);
        return YES;
    }
    return NO;
}

static void noctune_load_la_host_once(void) {
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        NSString *fwDir = [[NSBundle mainBundle] privateFrameworksPath];
        if (!fwDir || fwDir.length == 0) return;
        NSString *path = [fwDir stringByAppendingPathComponent:
            @"NoctuneLiveActivityHost.framework/NoctuneLiveActivityHost"];
        if (![[NSFileManager defaultManager] fileExistsAtPath:path]) return;
        g_la_host_handle = dlopen([path fileSystemRepresentation], RTLD_NOW | RTLD_LOCAL);
        if (!g_la_host_handle) return;
        g_la_host_init = (NoctuneLaHostInitFn)dlsym(g_la_host_handle, "noctune_la_host_init");
        g_la_host_is_supported =
            (NoctuneLaHostSupportedFn)dlsym(g_la_host_handle, "noctune_la_host_is_supported");
        g_la_host_update = (NoctuneLaHostUpdateFn)dlsym(g_la_host_handle, "noctune_la_host_update");
        g_la_host_end = (NoctuneLaHostEndFn)dlsym(g_la_host_handle, "noctune_la_host_end");
    });
}

static NSString *noctune_resolved_app_group_id(void) {
    id configured = [[NSBundle mainBundle] objectForInfoDictionaryKey:@"NoctuneAppGroupID"];
    if ([configured isKindOfClass:[NSString class]] && [(NSString *)configured length] > 0) {
        return (NSString *)configured;
    }
    NSString *bid = [[NSBundle mainBundle] bundleIdentifier];
    if (!bid || bid.length == 0) return nil;
    return [NSString stringWithFormat:@"group.%@", bid];
}

void noctune_ios_live_activity_init(NoctuneIosLaActionCallback cb) {
    g_la_action_cb = cb;
    noctune_register_la_darwin_observers();
    noctune_load_la_host_once();
    if (g_la_host_init != NULL) {
        g_la_host_init(noctune_dispatch_la_action);
    }
    int32_t pending = g_pending_la_action;
    g_pending_la_action = 0;
    if (pending > 0 && cb != NULL) {
        cb(pending);
    }
}

bool noctune_ios_live_activity_is_available(void) {
    noctune_load_la_host_once();
    if (g_la_host_is_supported == NULL) {
        return false;
    }
    return g_la_host_is_supported();
}

void noctune_ios_live_activity_update(const char *json_utf8) {
    if (!json_utf8 || json_utf8[0] == '\0') return;
    noctune_load_la_host_once();
    if (g_la_host_update != NULL) {
        g_la_host_update(json_utf8);
    }
}

void noctune_ios_live_activity_end(bool immediate) {
    noctune_load_la_host_once();
    if (g_la_host_end != NULL) {
        g_la_host_end(immediate);
    }
}

char *noctune_ios_live_activity_prepare_cover(const char *src_path_c, const char *track_id_c) {
    if (!src_path_c || !track_id_c || src_path_c[0] == '\0' || track_id_c[0] == '\0') {
        return NULL;
    }
    NSString *groupId = noctune_resolved_app_group_id();
    if (!groupId || groupId.length == 0) return NULL;
    NSFileManager *fm = [NSFileManager defaultManager];
    NSURL *container = [fm containerURLForSecurityApplicationGroupIdentifier:groupId];
    if (!container) {
        // Free Apple ID without App Group entitlement -> SwiftUI renders glowing vinyl fallback.
        return NULL;
    }
    NSString *srcPath = [NSString stringWithUTF8String:src_path_c];
    NSString *trackId = [NSString stringWithUTF8String:track_id_c];
    if (!srcPath || !trackId) return NULL;

    // Sanitize trackId into a safe single-segment JPEG filename.
    NSCharacterSet *allowed = [NSCharacterSet characterSetWithCharactersInString:
        @"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-"];
    NSMutableString *safe = [NSMutableString stringWithCapacity:trackId.length];
    for (NSUInteger i = 0; i < trackId.length && safe.length < 48; i++) {
        unichar ch = [trackId characterAtIndex:i];
        [safe appendString:([allowed characterIsMember:ch] ? [NSString stringWithCharacters:&ch length:1] : @"_")];
    }
    if (safe.length == 0) return NULL;
    NSString *fileName = [safe stringByAppendingString:@".jpg"];

    NSURL *dirUrl = [container URLByAppendingPathComponent:@"live_covers" isDirectory:YES];
    NSError *err = nil;
    if (![fm createDirectoryAtURL:dirUrl withIntermediateDirectories:YES attributes:nil error:&err]) {
        return NULL;
    }
    NSURL *dstUrl = [dirUrl URLByAppendingPathComponent:fileName isDirectory:NO];
    if ([fm fileExistsAtPath:dstUrl.path]) {
        return strdup([fileName UTF8String]);
    }

    UIImage *srcImg = [UIImage imageWithContentsOfFile:srcPath];
    if (!srcImg || srcImg.size.width <= 0.0 || srcImg.size.height <= 0.0) {
        return NULL;
    }
    CGFloat maxDim = 180.0;
    CGFloat scale = fmin(1.0, fmin(maxDim / srcImg.size.width, maxDim / srcImg.size.height));
    CGSize outSize = CGSizeMake(
        fmax(1.0, floor(srcImg.size.width * scale)),
        fmax(1.0, floor(srcImg.size.height * scale))
    );
    UIGraphicsImageRendererFormat *fmt = [[UIGraphicsImageRendererFormat alloc] init];
    fmt.scale = 1.0;
    fmt.opaque = YES;
    UIGraphicsImageRenderer *renderer = [[UIGraphicsImageRenderer alloc] initWithSize:outSize format:fmt];
    UIImage *scaled = [renderer imageWithActions:^(UIGraphicsImageRendererContext *ctx) {
        (void)ctx;
        [srcImg drawInRect:CGRectMake(0.0, 0.0, outSize.width, outSize.height)];
    }];
    NSData *jpeg = UIImageJPEGRepresentation(scaled, 0.82);
    if (!jpeg || jpeg.length == 0 || jpeg.length > 64 * 1024) {
        return NULL;
    }
    if (![jpeg writeToURL:dstUrl options:NSDataWritingAtomic error:&err]) {
        return NULL;
    }

    // Prune stale covers, keeping at most the 3 newest files.
    NSArray<NSURL *> *files = [fm contentsOfDirectoryAtURL:dirUrl
                                includingPropertiesForKeys:@[NSURLContentModificationDateKey]
                                                   options:NSDirectoryEnumerationSkipsHiddenFiles
                                                     error:nil];
    if (files.count > 3) {
        NSArray<NSURL *> *sorted = [files sortedArrayUsingComparator:^NSComparisonResult(NSURL *a, NSURL *b) {
            NSDate *da = nil;
            NSDate *db = nil;
            [a getResourceValue:&da forKey:NSURLContentModificationDateKey error:nil];
            [b getResourceValue:&db forKey:NSURLContentModificationDateKey error:nil];
            return [(db ?: [NSDate distantPast]) compare:(da ?: [NSDate distantPast])];
        }];
        for (NSUInteger i = 3; i < sorted.count; i++) {
            [fm removeItemAtURL:sorted[i] error:nil];
        }
    }

    return strdup([fileName UTF8String]);
}

static NSString *g_la_thumb_lock = @"noctune_la_thumb_lock";
static NSString *g_la_thumb_path = nil;
static NSString *g_la_thumb_b64 = nil;

static NSData *noctune_encode_cgimage(CGImageRef cgImg, CFStringRef uti, CGFloat quality) {
    if (!cgImg || !uti) return nil;
    NSMutableData *out = [NSMutableData data];
    CGImageDestinationRef dest =
        CGImageDestinationCreateWithData((__bridge CFMutableDataRef)out, uti, 1, NULL);
    if (!dest) return nil;
    NSDictionary *opts = @{(__bridge NSString *)kCGImageDestinationLossyCompressionQuality: @(quality)};
    CGImageDestinationAddImage(dest, cgImg, (__bridge CFDictionaryRef)opts);
    bool ok = CGImageDestinationFinalize(dest);
    CFRelease(dest);
    return (ok && out.length > 0) ? out : nil;
}

static UIImage *noctune_render_square_thumb(UIImage *srcImg, CGFloat side) {
    CGFloat w = srcImg.size.width;
    CGFloat h = srcImg.size.height;
    CGFloat crop = fmin(w, h);
    if (crop <= 0.0) return nil;
    CGFloat drawScale = side / crop;
    CGSize drawSize = CGSizeMake(w * drawScale, h * drawScale);
    CGPoint origin = CGPointMake((side - drawSize.width) * 0.5, (side - drawSize.height) * 0.5);

    UIGraphicsImageRendererFormat *fmt = [[UIGraphicsImageRendererFormat alloc] init];
    fmt.scale = 1.0;
    fmt.opaque = YES;
    UIGraphicsImageRenderer *renderer =
        [[UIGraphicsImageRenderer alloc] initWithSize:CGSizeMake(side, side) format:fmt];
    return [renderer imageWithActions:^(UIGraphicsImageRendererContext *ctx) {
        (void)ctx;
        [srcImg drawInRect:CGRectMake(origin.x, origin.y, drawSize.width, drawSize.height)];
    }];
}

char *noctune_ios_live_activity_encode_cover_thumb(const char *src_path_c) {
    if (!src_path_c || src_path_c[0] == '\0') return NULL;
    NSString *srcPath = [NSString stringWithUTF8String:src_path_c];
    if (!srcPath || srcPath.length == 0) return NULL;

    @synchronized (g_la_thumb_lock) {
        if (g_la_thumb_path != nil && [g_la_thumb_path isEqualToString:srcPath]) {
            return g_la_thumb_b64 ? strdup([g_la_thumb_b64 UTF8String]) : NULL;
        }
    }

    UIImage *srcImg = [UIImage imageWithContentsOfFile:srcPath];
    if (!srcImg || srcImg.size.width <= 0.0 || srcImg.size.height <= 0.0) {
        return NULL;
    }

    // Stay <= 1950 raw bytes (<= 2600 base64 chars) so total ActivityKit ContentState < 4096 bytes.
    const NSUInteger maxRawBytes = 1950;
    const struct {
        CGFloat side;
        CGFloat quality;
        bool heic;
    } ladder[] = {
        {96.0, 0.55, true},
        {80.0, 0.48, true},
        {68.0, 0.42, true},
        {56.0, 0.38, true},
        {64.0, 0.45, false},
        {52.0, 0.38, false},
        {44.0, 0.32, false},
    };
    const size_t ladderCount = sizeof(ladder) / sizeof(ladder[0]);
    NSString *bestB64 = nil;
    for (size_t i = 0; i < ladderCount; i++) {
        UIImage *sq = noctune_render_square_thumb(srcImg, ladder[i].side);
        if (!sq || !sq.CGImage) continue;
        CFStringRef uti = ladder[i].heic ? CFSTR("public.heic") : CFSTR("public.jpeg");
        NSData *encoded = noctune_encode_cgimage(sq.CGImage, uti, ladder[i].quality);
        if (encoded != nil && encoded.length > 0 && encoded.length <= maxRawBytes) {
            bestB64 = [encoded base64EncodedStringWithOptions:0];
            break;
        }
    }

    @synchronized (g_la_thumb_lock) {
        g_la_thumb_path = [srcPath copy];
        g_la_thumb_b64 = [bestB64 copy];
    }
    return bestB64 ? strdup([bestB64 UTF8String]) : NULL;
}

// -----------------------------------------------------------------------------
// iOS Keychain Vault Helpers for Noctune Connect v2
// Uses kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly (never synced to iCloud
// Keychain or unencrypted backups, readable during background CarPlay/audio).
// -----------------------------------------------------------------------------

static NSString *const kNoctuneConnectKeychainService = @"ru.nexys.noctune.connect";
static NSString *const kNoctuneConnectKeychainAccount = @"secrets_v2";

int32_t noctune_ios_keychain_seal(const uint8_t *data, size_t len) {
    if (!data || len == 0) {
        return (int32_t)errSecParam;
    }
    @autoreleasepool {
        NSData *secretData = [NSData dataWithBytes:data length:len];
        if (!secretData) {
            return (int32_t)errSecAllocate;
        }
        NSDictionary *query = @{
            (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
            (__bridge id)kSecAttrService: kNoctuneConnectKeychainService,
            (__bridge id)kSecAttrAccount: kNoctuneConnectKeychainAccount,
        };
        NSDictionary *updateAttrs = @{
            (__bridge id)kSecValueData: secretData,
            (__bridge id)kSecAttrAccessible: (__bridge id)kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        };
        OSStatus status = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)updateAttrs);
        if (status == errSecItemNotFound) {
            NSMutableDictionary *addAttrs = [query mutableCopy];
            [addAttrs addEntriesFromDictionary:updateAttrs];
            status = SecItemAdd((__bridge CFDictionaryRef)addAttrs, NULL);
            if (status == errSecDuplicateItem) {
                status = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)updateAttrs);
            }
        }
        return (int32_t)status;
    }
}

uint8_t *noctune_ios_keychain_open(size_t *out_len, int32_t *out_status) {
    if (out_len) *out_len = 0;
    if (out_status) *out_status = (int32_t)errSecParam;
    if (!out_len) {
        return NULL;
    }
    @autoreleasepool {
        NSDictionary *query = @{
            (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
            (__bridge id)kSecAttrService: kNoctuneConnectKeychainService,
            (__bridge id)kSecAttrAccount: kNoctuneConnectKeychainAccount,
            (__bridge id)kSecReturnData: @YES,
            (__bridge id)kSecMatchLimit: (__bridge id)kSecMatchLimitOne,
        };
        CFTypeRef result = NULL;
        OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &result);
        if (out_status) *out_status = (int32_t)status;
        if (status != errSecSuccess || !result) {
            if (result) CFRelease(result);
            return NULL;
        }
        NSData *data = (__bridge_transfer NSData *)result;
        if (![data isKindOfClass:[NSData class]] || data.length == 0) {
            if (out_status) *out_status = (int32_t)errSecItemNotFound;
            return NULL;
        }
        size_t len = (size_t)data.length;
        uint8_t *buf = (uint8_t *)malloc(len);
        if (!buf) {
            if (out_status) *out_status = (int32_t)errSecAllocate;
            return NULL;
        }
        memcpy(buf, data.bytes, len);
        *out_len = len;
        return buf;
    }
}

int32_t noctune_ios_keychain_delete(void) {
    @autoreleasepool {
        NSDictionary *query = @{
            (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
            (__bridge id)kSecAttrService: kNoctuneConnectKeychainService,
            (__bridge id)kSecAttrAccount: kNoctuneConnectKeychainAccount,
        };
        OSStatus status = SecItemDelete((__bridge CFDictionaryRef)query);
        return (status == errSecItemNotFound) ? (int32_t)errSecSuccess : (int32_t)status;
    }
}

void noctune_ios_free_bytes(uint8_t *ptr, size_t len) {
    if (ptr) {
        if (len > 0) {
            volatile uint8_t *p = (volatile uint8_t *)ptr;
            for (size_t i = 0; i < len; i++) {
                p[i] = 0;
            }
        }
        free(ptr);
    }
}

static UIBackgroundTaskIdentifier g_bg_task = 0;
static BOOL g_bg_task_active = NO;

void noctune_ios_begin_bg_task(void) {
    dispatch_block_t work = ^{
        UIApplication *app = [UIApplication sharedApplication];
        if (g_bg_task_active && g_bg_task != UIBackgroundTaskInvalid) {
            UIBackgroundTaskIdentifier prev = g_bg_task;
            g_bg_task_active = NO;
            g_bg_task = UIBackgroundTaskInvalid;
            [app endBackgroundTask:prev];
        }
        __block UIBackgroundTaskIdentifier tid = UIBackgroundTaskInvalid;
        tid = [app beginBackgroundTaskWithName:@"NoctuneBackgroundWork"
                             expirationHandler:^{
            if (g_bg_task_active && g_bg_task == tid) {
                g_bg_task_active = NO;
                g_bg_task = UIBackgroundTaskInvalid;
            }
            if (tid != UIBackgroundTaskInvalid) {
                [app endBackgroundTask:tid];
                tid = UIBackgroundTaskInvalid;
            }
        }];
        g_bg_task = tid;
        g_bg_task_active = (tid != UIBackgroundTaskInvalid);
    };
    if ([NSThread isMainThread]) {
        work();
    } else {
        dispatch_async(dispatch_get_main_queue(), work);
    }
}

void noctune_ios_end_bg_task(void) {
    dispatch_block_t work = ^{
        if (g_bg_task_active && g_bg_task != UIBackgroundTaskInvalid) {
            UIBackgroundTaskIdentifier prev = g_bg_task;
            g_bg_task_active = NO;
            g_bg_task = UIBackgroundTaskInvalid;
            [[UIApplication sharedApplication] endBackgroundTask:prev];
        }
    };
    if ([NSThread isMainThread]) {
        work();
    } else {
        dispatch_async(dispatch_get_main_queue(), work);
    }
}
