// The app's picture and badge in the Dock while it is not running: what
// threers::window::desktop::set_dock_at_rest left in its settings. The Dock
// loads this into a process of its own, not into the app.
#import <AppKit/AppKit.h>

@interface ThreersDockTilePlugIn : NSObject <NSDockTilePlugIn>
@property(strong) NSDockTile *tile;
@property(copy) NSString *app;
@end

@implementation ThreersDockTilePlugIn

- (void)setDockTile:(NSDockTile *)tile {
  NSDistributedNotificationCenter *center = NSDistributedNotificationCenter.defaultCenter;
  [center removeObserver:self];
  self.tile = tile;
  if (!tile) return;  // the app has left the Dock
  // …/Some.app/Contents/PlugIns/DockTile.docktileplugin
  NSURL *url = [NSBundle bundleForClass:self.class].bundleURL;
  for (int i = 0; i < 3; i++) url = url.URLByDeletingLastPathComponent;
  self.app = [NSBundle bundleWithURL:url].bundleIdentifier;
  if (!self.app) return;
  [center addObserver:self
             selector:@selector(show)
                 name:[self.app stringByAppendingString:@".dock"]
               object:nil];
  [self show];
}

- (NSString *)read:(NSString *)key {
  CFPropertyListRef v =
      CFPreferencesCopyAppValue((__bridge CFStringRef)key, (__bridge CFStringRef)self.app);
  id value = CFBridgingRelease(v);
  return [value isKindOfClass:NSString.class] ? value : @"";
}

- (void)show {
  CFPreferencesAppSynchronize((__bridge CFStringRef)self.app);
  NSString *icon = [self read:@"ThreersDockIcon"], *badge = [self read:@"ThreersDockBadge"];
  NSImage *image = icon.length ? [[NSImage alloc] initWithContentsOfFile:icon] : nil;
  self.tile.contentView = image ? [NSImageView imageViewWithImage:image] : nil;
  self.tile.badgeLabel = badge.length ? badge : nil;
  [self.tile display];
}

- (void)dealloc {
  [NSDistributedNotificationCenter.defaultCenter removeObserver:self];
}

@end
