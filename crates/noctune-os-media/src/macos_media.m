#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <MediaPlayer/MediaPlayer.h>
#import <QuartzCore/QuartzCore.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>

typedef void (*NoctuneMediaCallback)(int32_t event_kind, int64_t arg);

enum {
    NOCTUNE_EVT_PLAY = 1,
    NOCTUNE_EVT_PAUSE = 2,
    NOCTUNE_EVT_PLAY_PAUSE = 3,
    NOCTUNE_EVT_STOP = 4,
    NOCTUNE_EVT_NEXT = 5,
    NOCTUNE_EVT_PREVIOUS = 6,
    NOCTUNE_EVT_SET_POSITION_US = 7,
    NOCTUNE_EVT_SET_VOLUME_MILLE = 8,
    NOCTUNE_EVT_TOGGLE_LIKE = 9,
    NOCTUNE_EVT_RAISE = 10,
    NOCTUNE_EVT_QUIT = 11,
};

static NoctuneMediaCallback g_cb = NULL;

static NSImage *sf_symbol(NSString *name, CGFloat ptSize, NSFontWeight weight) {
    NSImage *img = [NSImage imageWithSystemSymbolName:name accessibilityDescription:nil];
    if (!img) return nil;
    NSImageSymbolConfiguration *cfg = [NSImageSymbolConfiguration configurationWithPointSize:ptSize weight:weight];
    NSImage *styled = [img imageWithSymbolConfiguration:cfg];
    return styled ?: img;
}

static NSString *fmt_mmss(double secs) {
    if (!isfinite(secs) || secs < 0.0) secs = 0.0;
    NSInteger total = (NSInteger)llround(floor(secs));
    return [NSString stringWithFormat:@"%ld:%02ld", (long)(total / 60), (long)(total % 60)];
}

@interface NoctuneFlippedView : NSView
@end
@implementation NoctuneFlippedView
- (BOOL)isFlipped { return YES; }
@end

@interface NoctunePassthroughImageView : NSImageView
@end
@implementation NoctunePassthroughImageView
- (NSView *)hitTest:(NSPoint)point { (void)point; return nil; }
@end

@interface NoctuneMenuBarTextView : NSView
@property (nonatomic, copy) NSString *trackTitle;
@property (nonatomic, copy) NSString *trackArtist;
@end

@implementation NoctuneMenuBarTextView
- (BOOL)isFlipped { return YES; }
- (NSView *)hitTest:(NSPoint)point { (void)point; return nil; }

- (CGFloat)preferredWidth {
    NSFont *titleFont = [NSFont systemFontOfSize:9.5 weight:NSFontWeightSemibold];
    NSFont *artistFont = [NSFont systemFontOfSize:8.5 weight:NSFontWeightRegular];
    CGFloat tw = self.trackTitle.length > 0
        ? ceil([self.trackTitle sizeWithAttributes:@{ NSFontAttributeName: titleFont }].width)
        : 0.0;
    CGFloat aw = self.trackArtist.length > 0
        ? ceil([self.trackArtist sizeWithAttributes:@{ NSFontAttributeName: artistFont }].width)
        : 0.0;
    CGFloat w = fmax(tw, aw) + 4.0;
    return fmin(fmax(w, 44.0), 150.0);
}

- (void)drawRect:(NSRect)dirtyRect {
    (void)dirtyRect;
    if (self.trackTitle.length == 0) return;

    NSMutableParagraphStyle *ps = [[NSMutableParagraphStyle alloc] init];
    ps.lineBreakMode = NSLineBreakByTruncatingTail;
    ps.alignment = NSTextAlignmentLeft;

    CGFloat w = self.bounds.size.width;
    CGFloat h = self.bounds.size.height;

    if (self.trackArtist.length > 0) {
        NSDictionary *titleAttrs = @{
            NSFontAttributeName: [NSFont systemFontOfSize:9.5 weight:NSFontWeightSemibold],
            NSForegroundColorAttributeName: [NSColor labelColor],
            NSParagraphStyleAttributeName: ps,
        };
        NSDictionary *artistAttrs = @{
            NSFontAttributeName: [NSFont systemFontOfSize:8.5 weight:NSFontWeightRegular],
            NSForegroundColorAttributeName: [NSColor secondaryLabelColor],
            NSParagraphStyleAttributeName: ps,
        };
        CGFloat topY = fmax(0.0, floor((h - 21.0) / 2.0));
        [self.trackTitle drawWithRect:NSMakeRect(0, topY, w, 12.0)
                              options:NSStringDrawingUsesLineFragmentOrigin | NSStringDrawingTruncatesLastVisibleLine
                           attributes:titleAttrs];
        [self.trackArtist drawWithRect:NSMakeRect(0, topY + 10.5, w, 11.0)
                               options:NSStringDrawingUsesLineFragmentOrigin | NSStringDrawingTruncatesLastVisibleLine
                            attributes:artistAttrs];
    } else {
        NSDictionary *titleAttrs = @{
            NSFontAttributeName: [NSFont systemFontOfSize:11.5 weight:NSFontWeightMedium],
            NSForegroundColorAttributeName: [NSColor labelColor],
            NSParagraphStyleAttributeName: ps,
        };
        CGFloat y = fmax(0.0, floor((h - 15.0) / 2.0));
        [self.trackTitle drawWithRect:NSMakeRect(0, y, w, 15.0)
                              options:NSStringDrawingUsesLineFragmentOrigin | NSStringDrawingTruncatesLastVisibleLine
                           attributes:titleAttrs];
    }
}
@end

@interface NoctuneMenuBarController : NSObject <NSPopoverDelegate>
@property (nonatomic, strong) NSStatusItem *statusItem;
@property (nonatomic, strong) NoctunePassthroughImageView *barCoverView;
@property (nonatomic, strong) NoctuneMenuBarTextView *barTextView;
@property (nonatomic, strong) NSButton *barPrevBtn;
@property (nonatomic, strong) NSButton *barPlayBtn;
@property (nonatomic, strong) NSButton *barNextBtn;

@property (nonatomic, strong) NSPopover *popover;
@property (nonatomic, strong) NSImageView *popCoverView;
@property (nonatomic, strong) NSTextField *popTitleLabel;
@property (nonatomic, strong) NSTextField *popArtistLabel;
@property (nonatomic, strong) NSTextField *popAlbumLabel;
@property (nonatomic, strong) NSButton *popLikeBtn;
@property (nonatomic, strong) NSSlider *popSeekSlider;
@property (nonatomic, strong) NSTextField *popElapsedLabel;
@property (nonatomic, strong) NSTextField *popDurationLabel;
@property (nonatomic, strong) NSButton *popPrevBtn;
@property (nonatomic, strong) NSButton *popPlayBtn;
@property (nonatomic, strong) NSButton *popNextBtn;
@property (nonatomic, strong) NSImageView *popVolIcon;
@property (nonatomic, strong) NSSlider *popVolSlider;

@property (nonatomic, strong) NSTimer *tickTimer;
@property (nonatomic, assign) int32_t status;
@property (nonatomic, assign) double durationSecs;
@property (nonatomic, assign) double basePosSecs;
@property (nonatomic, assign) CFAbsoluteTime basePosTime;
@property (nonatomic, assign) BOOL isLiked;
@property (nonatomic, assign) BOOL isSeeking;
@property (nonatomic, strong) NSString *cachedArtPath;
@property (nonatomic, strong) NSImage *cachedImage;
@property (nonatomic, strong) MPMediaItemArtwork *cachedArtwork;
@end

@implementation NoctuneMenuBarController

- (NSButton *)makeSymbolButton:(NSString *)sym
                        ptSize:(CGFloat)pt
                        weight:(NSFontWeight)w
                         frame:(NSRect)frame
                        action:(SEL)sel {
    NSButton *btn = [[NSButton alloc] initWithFrame:frame];
    btn.bordered = NO;
    btn.bezelStyle = NSBezelStyleInline;
    btn.buttonType = NSButtonTypeMomentaryChange;
    btn.imagePosition = NSImageOnly;
    btn.image = sf_symbol(sym, pt, w);
    btn.target = self;
    btn.action = sel;
    btn.focusRingType = NSFocusRingTypeNone;
    return btn;
}

- (void)setupUI {
    self.statusItem = [[NSStatusBar systemStatusBar] statusItemWithLength:NSVariableStatusItemLength];
    NSStatusBarButton *btn = self.statusItem.button;
    btn.title = @"";
    btn.image = nil;
    btn.target = self;
    btn.action = @selector(togglePopover:);
    btn.toolTip = @"Noctune";

    // Menu bar inline cover (18x18 rounded)
    self.barCoverView = [[NoctunePassthroughImageView alloc] initWithFrame:NSMakeRect(6, 2, 18, 18)];
    self.barCoverView.imageScaling = NSImageScaleProportionallyUpOrDown;
    self.barCoverView.wantsLayer = YES;
    self.barCoverView.layer.cornerRadius = 4.0;
    self.barCoverView.layer.masksToBounds = YES;
    self.barCoverView.image = sf_symbol(@"music.note", 13.0, NSFontWeightMedium);
    [btn addSubview:self.barCoverView];

    // Menu bar inline 2-line stacked Title + Artist view (CoreText drawn, zero bezel clipping)
    self.barTextView = [[NoctuneMenuBarTextView alloc] initWithFrame:NSMakeRect(30, 0, 110, 22)];
    self.barTextView.wantsLayer = YES;
    [btn addSubview:self.barTextView];

    // Menu bar inline transport controls (Prev / PlayPause / Next)
    self.barPrevBtn = [self makeSymbolButton:@"backward.fill" ptSize:10.5 weight:NSFontWeightSemibold frame:NSMakeRect(0, 1, 20, 20) action:@selector(onPrev:)];
    self.barPlayBtn = [self makeSymbolButton:@"play.fill" ptSize:11.5 weight:NSFontWeightSemibold frame:NSMakeRect(0, 1, 20, 20) action:@selector(onPlayPause:)];
    self.barNextBtn = [self makeSymbolButton:@"forward.fill" ptSize:10.5 weight:NSFontWeightSemibold frame:NSMakeRect(0, 1, 20, 20) action:@selector(onNext:)];
    self.barPrevBtn.hidden = YES;
    self.barPlayBtn.hidden = YES;
    self.barNextBtn.hidden = YES;
    [btn addSubview:self.barPrevBtn];
    [btn addSubview:self.barPlayBtn];
    [btn addSubview:self.barNextBtn];

    [self layoutStatusBarWithTitle:@"" artist:@"" hasTrack:NO];
    [self buildPopover];
}

- (void)layoutStatusBarWithTitle:(NSString *)title artist:(NSString *)artist hasTrack:(BOOL)hasTrack {
    NSStatusBarButton *btn = self.statusItem.button;
    if (!btn) return;
    CGFloat h = btn.bounds.size.height > 10 ? btn.bounds.size.height : 22.0;

    if (!hasTrack) {
        self.barCoverView.frame = NSMakeRect(6, floor((h - 16.0) / 2.0), 16, 16);
        self.barCoverView.layer.cornerRadius = 0.0;
        self.barCoverView.image = sf_symbol(@"music.note", 13.0, NSFontWeightMedium);
        self.barTextView.hidden = YES;
        self.barPrevBtn.hidden = YES;
        self.barPlayBtn.hidden = YES;
        self.barNextBtn.hidden = YES;
        self.statusItem.length = 28.0;
        [btn setNeedsDisplay:YES];
        return;
    }

    self.barTextView.hidden = NO;
    self.barPrevBtn.hidden = NO;
    self.barPlayBtn.hidden = NO;
    self.barNextBtn.hidden = NO;
    self.barTextView.trackTitle = title;
    self.barTextView.trackArtist = artist;

    CGFloat labelW = [self.barTextView preferredWidth];

    CGFloat x = 6.0;
    self.barCoverView.frame = NSMakeRect(x, floor((h - 18.0) / 2.0), 18.0, 18.0);
    self.barCoverView.layer.cornerRadius = 4.0;
    x += 18.0 + 6.0;

    self.barTextView.frame = NSMakeRect(x, 0.0, labelW, h);
    x += labelW + 5.0;

    CGFloat btnY = floor((h - 20.0) / 2.0);
    self.barPrevBtn.frame = NSMakeRect(x, btnY, 18.0, 20.0); x += 18.0;
    self.barPlayBtn.frame = NSMakeRect(x, btnY, 20.0, 20.0); x += 20.0;
    self.barNextBtn.frame = NSMakeRect(x, btnY, 18.0, 20.0); x += 18.0 + 5.0;

    self.statusItem.length = x;
    [self.barTextView setNeedsDisplay:YES];
    [btn setNeedsLayout:YES];
    [btn setNeedsDisplay:YES];
}

- (void)buildPopover {
    const CGFloat W = 320.0;
    const CGFloat H = 244.0;

    NSVisualEffectView *bg = [[NSVisualEffectView alloc] initWithFrame:NSMakeRect(0, 0, W, H)];
    bg.material = NSVisualEffectMaterialPopover;
    bg.blendingMode = NSVisualEffectBlendingModeBehindWindow;
    bg.state = NSVisualEffectStateActive;

    NoctuneFlippedView *root = [[NoctuneFlippedView alloc] initWithFrame:NSMakeRect(0, 0, W, H)];
    [bg addSubview:root];

    // Cover art (64x64 rounded)
    self.popCoverView = [[NSImageView alloc] initWithFrame:NSMakeRect(16, 16, 64, 64)];
    self.popCoverView.imageScaling = NSImageScaleProportionallyUpOrDown;
    self.popCoverView.wantsLayer = YES;
    self.popCoverView.layer.cornerRadius = 10.0;
    self.popCoverView.layer.masksToBounds = YES;
    self.popCoverView.layer.backgroundColor = [[NSColor colorWithWhite:1.0 alpha:0.06] CGColor];
    self.popCoverView.layer.borderWidth = 0.5;
    self.popCoverView.layer.borderColor = [[NSColor colorWithWhite:1.0 alpha:0.14] CGColor];
    self.popCoverView.image = sf_symbol(@"music.note", 26.0, NSFontWeightMedium);
    [root addSubview:self.popCoverView];

    // Title
    self.popTitleLabel = [NSTextField labelWithString:@"Ничего не играет"];
    self.popTitleLabel.frame = NSMakeRect(92, 18, 178, 20);
    self.popTitleLabel.font = [NSFont systemFontOfSize:14.0 weight:NSFontWeightSemibold];
    self.popTitleLabel.textColor = [NSColor labelColor];
    self.popTitleLabel.lineBreakMode = NSLineBreakByTruncatingTail;
    self.popTitleLabel.usesSingleLineMode = YES;
    [root addSubview:self.popTitleLabel];

    // Artist
    self.popArtistLabel = [NSTextField labelWithString:@"Noctune"];
    self.popArtistLabel.frame = NSMakeRect(92, 40, 178, 17);
    self.popArtistLabel.font = [NSFont systemFontOfSize:12.0 weight:NSFontWeightRegular];
    self.popArtistLabel.textColor = [NSColor secondaryLabelColor];
    self.popArtistLabel.lineBreakMode = NSLineBreakByTruncatingTail;
    self.popArtistLabel.usesSingleLineMode = YES;
    [root addSubview:self.popArtistLabel];

    // Album
    self.popAlbumLabel = [NSTextField labelWithString:@""];
    self.popAlbumLabel.frame = NSMakeRect(92, 59, 178, 15);
    self.popAlbumLabel.font = [NSFont systemFontOfSize:11.0 weight:NSFontWeightRegular];
    self.popAlbumLabel.textColor = [NSColor tertiaryLabelColor];
    self.popAlbumLabel.lineBreakMode = NSLineBreakByTruncatingTail;
    self.popAlbumLabel.usesSingleLineMode = YES;
    [root addSubview:self.popAlbumLabel];

    // Like button
    self.popLikeBtn = [self makeSymbolButton:@"heart" ptSize:16.0 weight:NSFontWeightMedium frame:NSMakeRect(276, 32, 28, 28) action:@selector(onToggleLike:)];
    self.popLikeBtn.contentTintColor = [NSColor secondaryLabelColor];
    self.popLikeBtn.toolTip = @"Нравится";
    [root addSubview:self.popLikeBtn];

    // Seek slider + timestamps
    self.popSeekSlider = [NSSlider sliderWithValue:0.0 minValue:0.0 maxValue:1.0 target:self action:@selector(onSeekSlider:)];
    self.popSeekSlider.frame = NSMakeRect(16, 94, W - 32, 18);
    self.popSeekSlider.continuous = YES;
    self.popSeekSlider.controlSize = NSControlSizeSmall;
    [root addSubview:self.popSeekSlider];

    self.popElapsedLabel = [NSTextField labelWithString:@"0:00"];
    self.popElapsedLabel.frame = NSMakeRect(16, 113, 64, 14);
    self.popElapsedLabel.font = [NSFont monospacedDigitSystemFontOfSize:10.0 weight:NSFontWeightRegular];
    self.popElapsedLabel.textColor = [NSColor secondaryLabelColor];
    [root addSubview:self.popElapsedLabel];

    self.popDurationLabel = [NSTextField labelWithString:@"0:00"];
    self.popDurationLabel.frame = NSMakeRect(W - 80, 113, 64, 14);
    self.popDurationLabel.alignment = NSTextAlignmentRight;
    self.popDurationLabel.font = [NSFont monospacedDigitSystemFontOfSize:10.0 weight:NSFontWeightRegular];
    self.popDurationLabel.textColor = [NSColor secondaryLabelColor];
    [root addSubview:self.popDurationLabel];

    // Transport controls
    self.popPrevBtn = [self makeSymbolButton:@"backward.fill" ptSize:18.0 weight:NSFontWeightSemibold frame:NSMakeRect(86, 136, 36, 32) action:@selector(onPrev:)];
    self.popPlayBtn = [self makeSymbolButton:@"play.circle.fill" ptSize:34.0 weight:NSFontWeightRegular frame:NSMakeRect(138, 128, 44, 44) action:@selector(onPlayPause:)];
    self.popNextBtn = [self makeSymbolButton:@"forward.fill" ptSize:18.0 weight:NSFontWeightSemibold frame:NSMakeRect(198, 136, 36, 32) action:@selector(onNext:)];
    [root addSubview:self.popPrevBtn];
    [root addSubview:self.popPlayBtn];
    [root addSubview:self.popNextBtn];

    // Volume row
    self.popVolIcon = [[NSImageView alloc] initWithFrame:NSMakeRect(16, 181, 16, 16)];
    self.popVolIcon.image = sf_symbol(@"speaker.wave.2.fill", 12.0, NSFontWeightMedium);
    self.popVolIcon.contentTintColor = [NSColor secondaryLabelColor];
    [root addSubview:self.popVolIcon];

    self.popVolSlider = [NSSlider sliderWithValue:0.8 minValue:0.0 maxValue:1.0 target:self action:@selector(onVolumeSlider:)];
    self.popVolSlider.frame = NSMakeRect(38, 180, W - 54, 18);
    self.popVolSlider.continuous = YES;
    self.popVolSlider.controlSize = NSControlSizeSmall;
    [root addSubview:self.popVolSlider];

    // Divider
    NSBox *sep = [[NSBox alloc] initWithFrame:NSMakeRect(16, 207, W - 32, 1)];
    sep.boxType = NSBoxSeparator;
    [root addSubview:sep];

    // Footer buttons
    NSButton *openBtn = [[NSButton alloc] initWithFrame:NSMakeRect(14, 213, 150, 24)];
    openBtn.bordered = NO;
    openBtn.buttonType = NSButtonTypeMomentaryChange;
    openBtn.imagePosition = NSImageLeft;
    openBtn.image = sf_symbol(@"macwindow", 12.0, NSFontWeightMedium);
    openBtn.title = @" Открыть окно";
    openBtn.font = [NSFont systemFontOfSize:12.0 weight:NSFontWeightMedium];
    openBtn.alignment = NSTextAlignmentLeft;
    openBtn.target = self;
    openBtn.action = @selector(onRaiseWindow:);
    [root addSubview:openBtn];

    NSButton *quitBtn = [[NSButton alloc] initWithFrame:NSMakeRect(W - 94, 213, 80, 24)];
    quitBtn.bordered = NO;
    quitBtn.buttonType = NSButtonTypeMomentaryChange;
    quitBtn.imagePosition = NSImageLeft;
    quitBtn.image = sf_symbol(@"power", 11.5, NSFontWeightMedium);
    quitBtn.title = @" Выйти";
    quitBtn.font = [NSFont systemFontOfSize:12.0 weight:NSFontWeightRegular];
    quitBtn.contentTintColor = [NSColor secondaryLabelColor];
    quitBtn.alignment = NSTextAlignmentRight;
    quitBtn.target = self;
    quitBtn.action = @selector(onQuit:);
    [root addSubview:quitBtn];

    NSViewController *vc = [[NSViewController alloc] init];
    vc.view = bg;

    self.popover = [[NSPopover alloc] init];
    self.popover.contentSize = NSMakeSize(W, H);
    self.popover.behavior = NSPopoverBehaviorTransient;
    self.popover.animates = YES;
    self.popover.delegate = self;
    self.popover.contentViewController = vc;
}

- (double)livePositionSecs {
    double pos = self.basePosSecs;
    if (self.status == 1) {
        pos += (CFAbsoluteTimeGetCurrent() - self.basePosTime);
    }
    if (self.durationSecs > 0.0) {
        if (pos > self.durationSecs) pos = self.durationSecs;
    }
    if (pos < 0.0) pos = 0.0;
    return pos;
}

- (void)refreshProgressUI {
    if (self.isSeeking) return;
    double pos = [self livePositionSecs];
    self.popSeekSlider.maxValue = self.durationSecs > 0.0 ? self.durationSecs : 1.0;
    self.popSeekSlider.doubleValue = pos;
    self.popElapsedLabel.stringValue = fmt_mmss(pos);
    self.popDurationLabel.stringValue = fmt_mmss(self.durationSecs);
}

- (void)togglePopover:(id)sender {
    (void)sender;
    if (self.popover.isShown) {
        [self.popover performClose:nil];
    } else if (self.statusItem.button) {
        [self refreshProgressUI];
        [self.popover showRelativeToRect:self.statusItem.button.bounds
                                  ofView:self.statusItem.button
                           preferredEdge:NSRectEdgeMinY];
        [self.popover.contentViewController.view.window makeKeyWindow];
        [self startTimer];
    }
}

- (void)popoverDidClose:(NSNotification *)notification {
    (void)notification;
    [self stopTimer];
}

- (void)startTimer {
    if (self.tickTimer) return;
    self.tickTimer = [NSTimer scheduledTimerWithTimeInterval:0.5
                                                      target:self
                                                    selector:@selector(onTick:)
                                                    userInfo:nil
                                                     repeats:YES];
}

- (void)stopTimer {
    [self.tickTimer invalidate];
    self.tickTimer = nil;
}

- (void)onTick:(NSTimer *)timer {
    (void)timer;
    if (self.popover.isShown) {
        [self refreshProgressUI];
    }
}

- (void)onPlayPause:(id)sender {
    (void)sender;
    if (g_cb) g_cb(NOCTUNE_EVT_PLAY_PAUSE, 0);
}

- (void)onNext:(id)sender {
    (void)sender;
    if (g_cb) g_cb(NOCTUNE_EVT_NEXT, 0);
}

- (void)onPrev:(id)sender {
    (void)sender;
    if (g_cb) g_cb(NOCTUNE_EVT_PREVIOUS, 0);
}

- (void)onToggleLike:(id)sender {
    (void)sender;
    if (g_cb) g_cb(NOCTUNE_EVT_TOGGLE_LIKE, 0);
}

- (void)onSeekSlider:(NSSlider *)slider {
    NSEvent *ev = [[NSApplication sharedApplication] currentEvent];
    double val = slider.doubleValue;
    self.popElapsedLabel.stringValue = fmt_mmss(val);
    if (ev && ev.type == NSEventTypeLeftMouseDragged) {
        self.isSeeking = YES;
        return;
    }
    self.isSeeking = NO;
    self.basePosSecs = val;
    self.basePosTime = CFAbsoluteTimeGetCurrent();
    if (g_cb) g_cb(NOCTUNE_EVT_SET_POSITION_US, (int64_t)(val * 1000000.0));
}

- (void)onVolumeSlider:(NSSlider *)slider {
    double v = fmin(fmax(slider.doubleValue, 0.0), 1.0);
    self.popVolIcon.image = sf_symbol(v <= 0.005 ? @"speaker.slash.fill" : @"speaker.wave.2.fill", 12.0, NSFontWeightMedium);
    if (g_cb) g_cb(NOCTUNE_EVT_SET_VOLUME_MILLE, (int64_t)llround(v * 1000.0));
}

- (void)onRaiseWindow:(id)sender {
    (void)sender;
    [self.popover performClose:nil];
    [[NSApplication sharedApplication] unhide:nil];
    [[NSApplication sharedApplication] activateIgnoringOtherApps:YES];
    for (NSWindow *win in [[NSApplication sharedApplication] windows]) {
        if (win.canBecomeMainWindow) {
            if (win.isMiniaturized) [win deminiaturize:nil];
            [win makeKeyAndOrderFront:nil];
        }
    }
    if (g_cb) g_cb(NOCTUNE_EVT_RAISE, 0);
}

- (void)onQuit:(id)sender {
    (void)sender;
    [self.popover performClose:nil];
    if (g_cb) g_cb(NOCTUNE_EVT_QUIT, 0);
}

- (void)updateState:(int32_t)status
              title:(NSString *)title
             artist:(NSString *)artist
              album:(NSString *)album
            artPath:(NSString *)artPath
       durationSecs:(double)durationSecs
       positionSecs:(double)positionSecs
             volume:(double)volume
            canNext:(BOOL)canNext
            canPrev:(BOOL)canPrev
            isLiked:(BOOL)isLiked {
    self.status = status;
    self.durationSecs = durationSecs;
    self.basePosSecs = positionSecs;
    self.basePosTime = CFAbsoluteTimeGetCurrent();
    self.isLiked = isLiked;

    // Load cover image if path changed
    if (artPath.length > 0 && ![artPath isEqualToString:self.cachedArtPath]) {
        NSImage *img = [[NSImage alloc] initWithContentsOfFile:artPath];
        if (img && img.size.width > 0 && img.size.height > 0) {
            self.cachedImage = img;
            self.cachedArtPath = [artPath copy];
            CGSize sz = CGSizeMake(img.size.width, img.size.height);
            self.cachedArtwork = [[MPMediaItemArtwork alloc] initWithBoundsSize:sz requestHandler:^NSImage * _Nonnull(CGSize size) {
                (void)size;
                return img;
            }];
        } else {
            self.cachedImage = nil;
            self.cachedArtwork = nil;
            self.cachedArtPath = nil;
        }
    } else if (artPath.length == 0) {
        self.cachedImage = nil;
        self.cachedArtwork = nil;
        self.cachedArtPath = nil;
    }

    BOOL hasTrack = (status != 0 && title.length > 0);
    BOOL isPlaying = (status == 1);

    // Update menu bar strip (2-line stacked Title + Artist)
    self.barPlayBtn.image = sf_symbol(isPlaying ? @"pause.fill" : @"play.fill", 11.5, NSFontWeightSemibold);
    self.barNextBtn.enabled = canNext;
    self.barPrevBtn.enabled = canPrev;
    [self layoutStatusBarWithTitle:title artist:artist hasTrack:hasTrack];
    if (hasTrack) {
        self.barCoverView.image = self.cachedImage ?: sf_symbol(@"music.note", 13.0, NSFontWeightMedium);
    }

    // Update popover UI
    self.popTitleLabel.stringValue = hasTrack ? title : @"Ничего не играет";
    self.popArtistLabel.stringValue = (hasTrack && artist.length > 0) ? artist : @"Noctune";
    self.popAlbumLabel.stringValue = hasTrack ? album : @"";
    self.popCoverView.image = self.cachedImage ?: sf_symbol(@"music.note", 26.0, NSFontWeightMedium);
    self.popPlayBtn.image = sf_symbol(isPlaying ? @"pause.circle.fill" : @"play.circle.fill", 34.0, NSFontWeightRegular);
    self.popNextBtn.enabled = canNext;
    self.popPrevBtn.enabled = canPrev;

    self.popLikeBtn.image = sf_symbol(isLiked ? @"heart.fill" : @"heart", 16.0, NSFontWeightMedium);
    self.popLikeBtn.contentTintColor = isLiked
        ? [NSColor colorWithSRGBRed:1.0 green:0.23 blue:0.36 alpha:1.0]
        : [NSColor secondaryLabelColor];
    self.popLikeBtn.enabled = hasTrack;

    self.popVolSlider.doubleValue = volume;
    self.popVolIcon.image = sf_symbol(volume <= 0.005 ? @"speaker.slash.fill" : @"speaker.wave.2.fill", 12.0, NSFontWeightMedium);

    [self refreshProgressUI];
}

@end

static BOOL g_commands_initialized = NO;
static BOOL g_menubar_visible = YES;
static NoctuneMenuBarController *g_controller = nil;

static void ensure_initialized_on_main(void) {
    if (!g_controller) {
        g_controller = [[NoctuneMenuBarController alloc] init];
        [g_controller setupUI];
        g_controller.statusItem.visible = g_menubar_visible;
    }
    if (g_commands_initialized) {
        return;
    }
    g_commands_initialized = YES;

    MPRemoteCommandCenter *cc = [MPRemoteCommandCenter sharedCommandCenter];

    cc.playCommand.enabled = YES;
    [cc.playCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(NOCTUNE_EVT_PLAY, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.pauseCommand.enabled = YES;
    [cc.pauseCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(NOCTUNE_EVT_PAUSE, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.togglePlayPauseCommand.enabled = YES;
    [cc.togglePlayPauseCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(NOCTUNE_EVT_PLAY_PAUSE, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.stopCommand.enabled = YES;
    [cc.stopCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(NOCTUNE_EVT_STOP, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.nextTrackCommand.enabled = YES;
    [cc.nextTrackCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(NOCTUNE_EVT_NEXT, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.previousTrackCommand.enabled = YES;
    [cc.previousTrackCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        (void)event;
        if (g_cb) g_cb(NOCTUNE_EVT_PREVIOUS, 0);
        return MPRemoteCommandHandlerStatusSuccess;
    }];

    cc.changePlaybackPositionCommand.enabled = YES;
    [cc.changePlaybackPositionCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent * _Nonnull event) {
        if ([event isKindOfClass:[MPChangePlaybackPositionCommandEvent class]]) {
            MPChangePlaybackPositionCommandEvent *posEv = (MPChangePlaybackPositionCommandEvent *)event;
            int64_t posUs = (int64_t)(posEv.positionTime * 1000000.0);
            if (g_cb) g_cb(NOCTUNE_EVT_SET_POSITION_US, posUs);
            return MPRemoteCommandHandlerStatusSuccess;
        }
        return MPRemoteCommandHandlerStatusCommandFailed;
    }];
}

void noctune_macos_media_init(NoctuneMediaCallback cb) {
    g_cb = cb;
    dispatch_async(dispatch_get_main_queue(), ^{
        ensure_initialized_on_main();
    });
}

void noctune_macos_media_update(
    int32_t status,
    const char *title_c,
    const char *artist_c,
    const char *album_c,
    const char *art_path_c,
    double duration_secs,
    double position_secs,
    double volume,
    bool can_next,
    bool can_prev,
    bool is_liked
) {
    NSString *title = title_c ? [NSString stringWithUTF8String:title_c] : @"";
    NSString *artist = artist_c ? [NSString stringWithUTF8String:artist_c] : @"";
    NSString *album = album_c ? [NSString stringWithUTF8String:album_c] : @"";
    NSString *artPath = art_path_c ? [NSString stringWithUTF8String:art_path_c] : @"";

    dispatch_async(dispatch_get_main_queue(), ^{
        ensure_initialized_on_main();

        [g_controller updateState:status
                            title:title
                           artist:artist
                            album:album
                          artPath:artPath
                     durationSecs:duration_secs
                     positionSecs:position_secs
                           volume:volume
                          canNext:can_next ? YES : NO
                          canPrev:can_prev ? YES : NO
                          isLiked:is_liked ? YES : NO];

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
        if (g_controller.cachedArtwork != nil) {
            info[MPMediaItemPropertyArtwork] = g_controller.cachedArtwork;
        }

        center.nowPlayingInfo = info;
        center.playbackState = (status == 1)
            ? MPNowPlayingPlaybackStatePlaying
            : MPNowPlayingPlaybackStatePaused;
    });
}

void noctune_macos_media_set_menubar_visible(bool visible) {
    dispatch_async(dispatch_get_main_queue(), ^{
        g_menubar_visible = visible ? YES : NO;
        if (g_controller && g_controller.statusItem) {
            if (!g_menubar_visible && g_controller.popover.isShown) {
                [g_controller.popover performClose:nil];
            }
            g_controller.statusItem.visible = g_menubar_visible;
        }
    });
}

void noctune_macos_media_seeked(double position_secs) {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (g_controller) {
            g_controller.basePosSecs = position_secs >= 0.0 ? position_secs : 0.0;
            g_controller.basePosTime = CFAbsoluteTimeGetCurrent();
            [g_controller refreshProgressUI];
        }
        MPNowPlayingInfoCenter *center = [MPNowPlayingInfoCenter defaultCenter];
        NSDictionary *cur = center.nowPlayingInfo;
        if (cur != nil) {
            NSMutableDictionary *next = [cur mutableCopy];
            next[MPNowPlayingInfoPropertyElapsedPlaybackTime] = @(position_secs >= 0.0 ? position_secs : 0.0);
            center.nowPlayingInfo = next;
        }
    });
}
