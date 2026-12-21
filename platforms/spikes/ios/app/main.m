#import <UIKit/UIKit.h>
#import <Foundation/Foundation.h>
#import <Security/Security.h>
int lo_ios_roundtrip(const char *dir);
int lo_ios_stage_kill(const char *dir);
int lo_ios_recover(const char *dir);

static BOOL keychainRoundtrip(NSMutableString *log) {
    NSDictionary *q = @{
        (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService: @"com.loremesh.lospikeios.spike",
        (__bridge id)kSecAttrAccount: @"spike"
    };
    NSMutableDictionary *read = [q mutableCopy];
    read[(__bridge id)kSecReturnData] = @YES;
    read[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitOne;
    CFTypeRef data = NULL;
    OSStatus s = SecItemCopyMatching((__bridge CFDictionaryRef)read, &data);
    if (s == errSecSuccess && data) {
        NSString *pt = [[NSString alloc] initWithData:(__bridge_transfer NSData *)data encoding:NSUTF8StringEncoding];
        [log appendFormat:@"KEYCHAIN_REOPEN pt=%@\n", pt];
        return [pt isEqualToString:@"keychain-secret-v1"];
    }
    if (s != errSecItemNotFound) {
        [log appendFormat:@"KEYCHAIN_READ_STATUS %d\n", (int)s];
        return NO;
    }
    NSMutableDictionary *add = [q mutableCopy];
    add[(__bridge id)kSecValueData] = [@"keychain-secret-v1" dataUsingEncoding:NSUTF8StringEncoding];
    add[(__bridge id)kSecAttrAccessible] = (__bridge id)kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly;
    s = SecItemAdd((__bridge CFDictionaryRef)add, NULL);
    [log appendFormat:@"KEYCHAIN_ADD status=%d\n", (int)s];
    return s == errSecSuccess;
}

static void runSpike(void) {
    NSArray *docs = NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES);
    NSString *dir = [docs.firstObject stringByAppendingPathComponent:@"lospike"];
    const char *c = dir.UTF8String;
    NSArray *args = NSProcessInfo.processInfo.arguments;
    NSString *mode = args.count > 1 ? args[1] : @"normal";
    NSMutableString *log = [NSMutableString string];
    [log appendFormat:@"START mode=%@ pid=%d dir=%@\n", mode, getpid(), dir];
    if ([mode isEqualToString:@"kill"]) {
        int r = lo_ios_stage_kill(c);
        [log appendFormat:@"STAGE_KILL result=%d\n", r];
        [log writeToFile:[dir stringByAppendingPathComponent:@"stage.log"] atomically:YES encoding:NSUTF8StringEncoding error:nil];
        NSLog(@"%@", log);
        _exit(9);
    }
    int rec = lo_ios_recover(c);
    [log appendFormat:@"RECOVER result=%d\n", rec];
    int rt = lo_ios_roundtrip(c);
    [log appendFormat:@"ROUNDTRIP result=%d\n", rt];
    BOOL recOk = [mode isEqualToString:@"recover"] ? (rec == 1) : (rec == 1 || rec == -1);
    BOOL kc = keychainRoundtrip(log);
    [log appendFormat:@"KEYCHAIN result=%d\n", kc ? 1 : 0];
    int ok = (rt == 1) && recOk && kc;
    [log appendFormat:@"RESULT ok=%d rec=%d\n", ok, rec];
    [log writeToFile:[dir stringByAppendingPathComponent:@"result.txt"] atomically:YES encoding:NSUTF8StringEncoding error:nil];
    NSLog(@"%@", log);
}

@interface SpikeViewController : UIViewController <UIDocumentPickerDelegate>
@property (nonatomic, strong) NSString *mode;
@property (nonatomic, strong) NSString *dir;
@property (nonatomic, strong) NSMutableString *spikeLog;
@property (nonatomic, assign) BOOL startedFlow;
@end

@implementation SpikeViewController
- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = [UIColor systemBackgroundColor];
    self.spikeLog = [NSMutableString string];
    NSArray *docs = NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES);
    self.dir = [docs.firstObject stringByAppendingPathComponent:@"lospike"];
    [[NSFileManager defaultManager] createDirectoryAtPath:self.dir withIntermediateDirectories:YES attributes:nil error:nil];
    UILabel *label = [UILabel new];
    label.translatesAutoresizingMaskIntoConstraints = NO;
    label.numberOfLines = 0;
    label.text = [NSString stringWithFormat:@"LoSpike mode=%@", self.mode];
    label.accessibilityIdentifier = @"spike-status";
    [self.view addSubview:label];
    [NSLayoutConstraint activateConstraints:@[
        [label.leadingAnchor constraintEqualToAnchor:self.view.leadingAnchor constant:20],
        [label.trailingAnchor constraintEqualToAnchor:self.view.trailingAnchor constant:-20],
        [label.topAnchor constraintEqualToAnchor:self.view.safeAreaLayoutGuide.topAnchor constant:20]
    ]];
    UIButton *button = [UIButton buttonWithType:UIButtonTypeSystem];
    button.translatesAutoresizingMaskIntoConstraints = NO;
    [button setTitle:@"Pick External File" forState:UIControlStateNormal];
    button.accessibilityIdentifier = @"pick-file-button";
    [button addTarget:self action:@selector(presentPicker) forControlEvents:UIControlEventTouchUpInside];
    [self.view addSubview:button];
    [NSLayoutConstraint activateConstraints:@[
        [button.centerXAnchor constraintEqualToAnchor:self.view.centerXAnchor],
        [button.topAnchor constraintEqualToAnchor:label.bottomAnchor constant:30]
    ]];
}
- (void)viewDidAppear:(BOOL)animated {
    [super viewDidAppear:animated];
    if (self.startedFlow) return;
    self.startedFlow = YES;
    if ([self.mode isEqualToString:@"picker"]) {
        [self presentPicker];
    } else if ([self.mode isEqualToString:@"bookmark"] || [self.mode isEqualToString:@"revoke"]) {
        [self runBookmarkCheck];
    }
}
- (void)append:(NSString *)line {
    [self.spikeLog appendFormat:@"%@\n", line];
    NSLog(@"%@", line);
}
- (void)writeResult:(BOOL)ok extra:(NSString *)extra {
    [self append:[NSString stringWithFormat:@"RESULT ok=%d %@", ok ? 1 : 0, extra ?: @""]];
    [self.spikeLog writeToFile:[self.dir stringByAppendingPathComponent:@"result.txt"] atomically:YES encoding:NSUTF8StringEncoding error:nil];
}
- (void)presentPicker {
    UIDocumentPickerViewController *picker = [[UIDocumentPickerViewController alloc] initWithDocumentTypes:@[@"public.data"] inMode:UIDocumentPickerModeOpen];
    picker.delegate = self;
    picker.allowsMultipleSelection = NO;
    picker.modalPresentationStyle = UIModalPresentationFullScreen;
    [self presentViewController:picker animated:YES completion:nil];
}
- (void)runBookmarkCheck {
    NSData *bookmark = [NSData dataWithContentsOfFile:[self.dir stringByAppendingPathComponent:@"bookmark.data"]];
    [self append:[NSString stringWithFormat:@"BOOKMARK_READ bytes=%lu", (unsigned long)bookmark.length]];
    if (!bookmark) {
        [self writeResult:NO extra:@"reason=no_bookmark"];
        return;
    }
    BOOL stale = NO;
    NSError *err = nil;
    NSURL *url = [NSURL URLByResolvingBookmarkData:bookmark options:0 relativeToURL:nil bookmarkDataIsStale:&stale error:&err];
    [self append:[NSString stringWithFormat:@"BOOKMARK_RESOLVE ok=%d stale=%d error=%@", url != nil ? 1 : 0, stale ? 1 : 0, err.localizedDescription ?: @"none"]];
    BOOL started = url ? [url startAccessingSecurityScopedResource] : NO;
    NSData *data = url ? [NSData dataWithContentsOfURL:url] : nil;
    NSString *content = data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
    [self append:[NSString stringWithFormat:@"BOOKMARK_OPEN started=%d bytes=%lu content=%@ path=%@", started ? 1 : 0, (unsigned long)data.length, content ?: @"<nil>", url.path ?: @"<nil>"]];
    if (started) [url stopAccessingSecurityScopedResource];
    BOOL allowed = started && content && [content isEqualToString:@"external-auth-v1"];
    if ([self.mode isEqualToString:@"revoke"]) {
        [self append:[NSString stringWithFormat:@"BOOKMARK_REVOKE denied=%d", allowed ? 0 : 1]];
        [self writeResult:!allowed extra:@"kind=revoke"];
    } else {
        [self writeResult:allowed extra:@"kind=bookmark"];
    }
}
- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)controller {
    [self append:@"PICKER_CANCELLED"];
    [self writeResult:NO extra:@"reason=cancelled"];
}
- (void)documentPicker:(UIDocumentPickerViewController *)controller didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    NSURL *url = urls.firstObject;
    [self append:[NSString stringWithFormat:@"PICKER_PICKED path=%@", url.path ?: @"<nil>"]];
    if (!url) {
        [self writeResult:NO extra:@"reason=no_url"];
        return;
    }
    BOOL started = [url startAccessingSecurityScopedResource];
    NSData *data = [NSData dataWithContentsOfURL:url];
    NSString *content = data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
    [self append:[NSString stringWithFormat:@"PICKER_ACCESS started=%d bytes=%lu content=%@", started ? 1 : 0, (unsigned long)data.length, content ?: @"<nil>"]];
    NSError *err = nil;
    NSData *bookmark = [url bookmarkDataWithOptions:0 includingResourceValuesForKeys:nil relativeToURL:nil error:&err];
    if (bookmark) {
        [bookmark writeToFile:[self.dir stringByAppendingPathComponent:@"bookmark.data"] atomically:YES];
    }
    [self append:[NSString stringWithFormat:@"BOOKMARK_SAVE ok=%d bytes=%lu error=%@", bookmark != nil ? 1 : 0, (unsigned long)bookmark.length, err.localizedDescription ?: @"none"]];
    if (started) [url stopAccessingSecurityScopedResource];
    NSData *afterStop = [NSData dataWithContentsOfURL:url];
    [self append:[NSString stringWithFormat:@"AFTER_STOP_ACCESS readable=%d", afterStop != nil ? 1 : 0]];
    BOOL ok = started && content && [content isEqualToString:@"external-auth-v1"] && bookmark != nil;
    [self writeResult:ok extra:[NSString stringWithFormat:@"kind=picker after_stop_readable=%d", afterStop != nil ? 1 : 0]];
}
@end

@interface AppDelegate : UIResponder <UIApplicationDelegate>
@end
@implementation AppDelegate
- (BOOL)application:(UIApplication *)app didFinishLaunchingWithOptions:(NSDictionary *)opts { return YES; }
@end

@interface SceneDelegate : UIResponder <UIWindowSceneDelegate>
@property (strong, nonatomic) UIWindow *window;
@end
@implementation SceneDelegate
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session options:(UISceneConnectionOptions *)options {
    self.window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
    NSArray *args = NSProcessInfo.processInfo.arguments;
    NSString *mode = args.count > 1 ? args[1] : @"normal";
    if ([mode isEqualToString:@"picker"] || [mode isEqualToString:@"bookmark"] || [mode isEqualToString:@"revoke"]) {
        SpikeViewController *vc = [SpikeViewController new];
        vc.mode = mode;
        self.window.rootViewController = vc;
        [self.window makeKeyAndVisible];
    } else {
        UIViewController *vc = [UIViewController new];
        vc.view.backgroundColor = [UIColor systemBackgroundColor];
        self.window.rootViewController = vc;
        [self.window makeKeyAndVisible];
        runSpike();
    }
}
@end

int main(int argc, char * argv[]) {
    @autoreleasepool { return UIApplicationMain(argc, argv, nil, NSStringFromClass([AppDelegate class])); }
}
