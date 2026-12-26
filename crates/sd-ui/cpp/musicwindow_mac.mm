#import <AppKit/AppKit.h>
#import <WebKit/WebKit.h>
#include "cpp/musicwindow.h"

// Keep sign-in popups in the same WebKit session, including window.opener.
// Closing the main window tears down its page so hidden audio cannot continue.
@interface OrpheusMusicPage : NSObject <WKUIDelegate, NSWindowDelegate, WKNavigationDelegate>
@property(retain) NSWindow *window;
@property(retain) WKWebView *page;
@property(retain) NSMutableArray *children;
@property double gain;
@end
@implementation OrpheusMusicPage
- (void)show:(WKWebViewConfiguration *)config {
    if (!self.window) {
        self.window = [[[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,980,660)
            styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskResizable|NSWindowStyleMaskMiniaturizable
            backing:NSBackingStoreBuffered defer:NO] autorelease];
        self.window.releasedWhenClosed = NO;
        self.window.title = @"Яндекс Музыка";
        self.window.delegate = self;
        self.page = [[[WKWebView alloc] initWithFrame:self.window.contentView.bounds configuration:config] autorelease];
        self.page.UIDelegate = self;
        self.page.navigationDelegate = self;
        self.page.allowsBackForwardNavigationGestures = YES;
        self.window.contentView = self.page;
        self.children = [NSMutableArray array];
        [self.window center];
    }
    [self.window makeKeyAndOrderFront:nil];
}
- (WKWebView *)webView:(WKWebView *)view createWebViewWithConfiguration:(WKWebViewConfiguration *)config
        forNavigationAction:(WKNavigationAction *)action windowFeatures:(WKWindowFeatures *)features {
    OrpheusMusicPage *child = [[[OrpheusMusicPage alloc] init] autorelease];
    [self.children addObject:child];
    [child show:config];
    return child.page;
}
- (void)webViewDidClose:(WKWebView *)view { [self.window close]; }
- (void)applyGain {
    [self.page evaluateJavaScript:[NSString stringWithFormat:@"window.__orpheusVolume?.(%f)",self.gain] completionHandler:nil];
}
- (void)webView:(WKWebView *)view didFinishNavigation:(WKNavigation *)navigation { [self applyGain]; }
- (void)windowWillClose:(NSNotification *)note {
    for (OrpheusMusicPage *child in self.children) [child.window close];
    self.children = nil;
    self.page.UIDelegate = nil;
    self.page.navigationDelegate = nil;
    [self.page stopLoading];
    self.window.contentView = nil;
    self.page = nil;
    self.window.delegate = nil;
    self.window = nil;
}
- (void)webView:(WKWebView *)view didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    if (error.code == NSURLErrorCancelled) return;
    NSAlert *alert = [NSAlert alertWithError:error];
    [alert beginSheetModalForWindow:self.window completionHandler:nil];
}
@end

MusicWebWindow::~MusicWebWindow() { close(); }
void MusicWebWindow::setGain(double value) {
    if (gain==value) return;
    gain=value;
    OrpheusMusicPage *host=(OrpheusMusicPage *)native;
    host.gain=value;
    [host applyGain];
}
void MusicWebWindow::open() {
    if (!native) native = [[OrpheusMusicPage alloc] init];
    OrpheusMusicPage *host = (OrpheusMusicPage *)native;
    if (host.window) { [host.window makeKeyAndOrderFront:nil]; return; }
    WKWebViewConfiguration *config=[[[WKWebViewConfiguration alloc] init] autorelease];
    host.gain=gain;
    NSString *source=[NSString stringWithUTF8String:R"JS(
    (()=>{if(!/^music\.yandex\.(ru|com|by|kz)$/.test(location.hostname))return;
    const media=new Set(),base=new WeakMap(),p=HTMLMediaElement.prototype,d=Object.getOwnPropertyDescriptor(p,'volume');
    let gain=INITIAL_GAIN;
    function sync(m){if(!base.has(m))base.set(m,d.get.call(m));media.add(m);d.set.call(m,Math.min(1,base.get(m)*gain))}
    Object.defineProperty(p,'volume',{configurable:true,get(){return base.get(this)??d.get.call(this)},set(v){if(v<0||v>1||!Number.isFinite(+v))return d.set.call(this,v);base.set(this,+v);sync(this)}});
    const play=p.play;p.play=function(){sync(this);return play.apply(this,arguments)};
    document.addEventListener('play',e=>{if(e.target instanceof HTMLMediaElement)sync(e.target)},true);
    window.__orpheusVolume=v=>{gain=v;for(const m of media){if(m.paused&&!m.isConnected)media.delete(m);else sync(m)}};
    // WebKit's native HTML drag crosses the window boundary as a URL.
    const track='a[href*="/track/"]';
    const link=e=>e.target.closest?.(track)||e.target.closest?.('[data-test-id="TRACK_ROW"],[class*="Track_root__"]')?.querySelector(track);
    document.addEventListener('pointerdown',e=>{if(link(e)&&!e.target.closest('button,input'))e.target.draggable=true},true);
    document.addEventListener('dragstart',e=>{const a=link(e);if(!a)return;e.dataTransfer.setData('text/uri-list',a.href);e.dataTransfer.setData('text/plain',a.href);e.dataTransfer.effectAllowed='copy'},true);
    })()
    )JS"];
    source=[source stringByReplacingOccurrencesOfString:@"INITIAL_GAIN" withString:[NSString stringWithFormat:@"%f",gain]];
    [config.userContentController addUserScript:[[[WKUserScript alloc] initWithSource:source injectionTime:WKUserScriptInjectionTimeAtDocumentStart forMainFrameOnly:YES] autorelease]];
    [host show:config];
    [host.page loadRequest:[NSURLRequest requestWithURL:[NSURL URLWithString:@"https://music.yandex.ru/"]]];
}
void MusicWebWindow::close() {
    OrpheusMusicPage *host = (OrpheusMusicPage *)native;
    [host.window close];
    [host release];
    native = nullptr;
}
