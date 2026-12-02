#import <AppKit/AppKit.h>

@interface TKSReceiverMenu : NSObject
@property(nonatomic) NSInteger action;
- (void)command:(NSMenuItem *)sender;

@end
@implementation TKSReceiverMenu
- (void)command:(NSMenuItem *)sender { self.action = sender.tag; }
@end
static NSStatusItem *receiverItem;
static TKSReceiverMenu *receiverMenu;
static NSString *text(const char *s) { return [NSString stringWithUTF8String:s]; }

void tks_app_init(void) {
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
    [NSApp finishLaunching];
    [NSApp activateIgnoringOtherApps:YES];
}
static NSAlert *dialog(const char *title, const char *message) {
    NSAlert *alert = [[NSAlert alloc] init];
    alert.messageText = text(title);
    alert.informativeText = text(message);
    return alert;
}
// Returns the selected index, or -1 for Cancel.
int tks_choose(const char *title, const char *message, const char **items, int count, const char *action) {
    @autoreleasepool {
        NSAlert *alert = dialog(title,message);
        NSPopUpButton *choices = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(0,0,330,28) pullsDown:NO];
        for (int i=0; i<count; i++) [choices addItemWithTitle:text(items[i])];
        alert.accessoryView = choices;
        [alert addButtonWithTitle:text(action)];
        [alert addButtonWithTitle:@"Cancel"];
        return [alert runModal] == NSAlertFirstButtonReturn ? (int)choices.indexOfSelectedItem : -1;
    }
}
char *tks_address(void) {
    @autoreleasepool {
        NSAlert *alert=dialog("Find a host","Make the host visible, then enter its LAN IPv4 address.");
        NSTextField *field=[[NSTextField alloc] initWithFrame:NSMakeRect(0,0,280,24)];
        alert.accessoryView=field;
        alert.window.initialFirstResponder=field;
        [alert addButtonWithTitle:@"Find Host"]; [alert addButtonWithTitle:@"Cancel"];
        return [alert runModal]==NSAlertFirstButtonReturn ? strdup(field.stringValue.UTF8String) : NULL;
    }
}
void tks_free(char *p) { free(p); }
int tks_confirm(const char *code, const char *message) {
    @autoreleasepool {
        NSAlert *alert=dialog(code,message);
        [alert addButtonWithTitle:@"Codes Match"]; [alert addButtonWithTitle:@"Decline"];
        return [alert runModal]==NSAlertFirstButtonReturn;
    }
}
void tks_error(const char *message) {
    @autoreleasepool { [dialog("TideDesk Keyboard Share",message) runModal]; }
}
static void addCommand(NSMenu *menu, NSString *label, NSInteger tag) {
    NSMenuItem *item = [menu addItemWithTitle:label action:@selector(command:) keyEquivalent:@""];
    item.tag = tag;
    item.target = receiverMenu;
}
// state: 0 disconnected, 1 standby, 2 receiving, 3 waiting to reconnect.
// saved: the name of the host this Mac dials again, or an empty string.
void tks_status(const char *message, int state, int guest, const char *saved) {
    @autoreleasepool {
        if (!receiverMenu) {
            receiverMenu = [TKSReceiverMenu new];
            receiverItem = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
        }
        NSString *status = text(message);
        NSString *host = text(saved);
        NSArray *symbols = @[@"circle.dashed", @"pause.circle", @"keyboard", @"arrow.clockwise.circle"];
        NSArray *fallback = @[@"○", @"Ⅱ", @"⌨", @"↻"];
        NSStatusBarButton *button = receiverItem.button;
        button.image = [NSImage imageWithSystemSymbolName:symbols[state] accessibilityDescription:status];
        button.imagePosition = NSImageLeading;
        NSString *number = guest >= 1 ? [NSString stringWithFormat:@"%d",guest] : @"";
        button.title = button.image ? number : [fallback[state] stringByAppendingString:number];
        button.toolTip = status;
        NSMenu *menu = [NSMenu new];
        [menu addItemWithTitle:status action:nil keyEquivalent:@""];
        [menu addItem:NSMenuItem.separatorItem];
        if (state == 0) {
            if (host.length) addCommand(menu, [@"Reconnect to " stringByAppendingString:host], 5);
            addCommand(menu, @"Pair with a host…", 1);
            if (host.length) addCommand(menu, [@"Forget " stringByAppendingString:host], 4);
            addCommand(menu, @"Quit", 2);
        } else if (state == 3) {
            addCommand(menu, @"Stop reconnecting", 3);
            addCommand(menu, @"Quit", 2);
        } else {
            addCommand(menu, @"Disconnect", 3);
        }
        receiverItem.menu = menu;
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    }
}
int tks_menu_action(void) {
    NSInteger action = receiverMenu.action;
    receiverMenu.action = 0;
    return (int)action;
}
int tks_closed(void) {
    @autoreleasepool {
        NSEvent *event;
        while ((event=[NSApp nextEventMatchingMask:NSEventMaskAny untilDate:[NSDate distantPast]
                  inMode:NSDefaultRunLoopMode dequeue:YES])) [NSApp sendEvent:event];
        [NSApp updateWindows];
        if (receiverMenu.action != 3) return 0;
        receiverMenu.action = 0;
        return 1;
    }
}
