//! AppKit code GPUI doesn't cover: resizing the panel from its top edge, choosing which clicks give it the
//! keys, moving the keys between this app and Rex, the folder chooser, pausing on lock and sleep, and
//! telling when another app records from the microphone. A Windows build needs its own versions.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    ptr::{self, NonNull},
    time::Duration,
};

use block2::RcBlock;
use gpui::{AsyncApp, Bounds, Pixels, Window, point, px};
use objc2::{
    MainThreadMarker, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSEvent, NSModalResponse, NSModalResponseOK, NSOpenPanel,
    NSPasteboard, NSPasteboardNameDrag, NSPasteboardTypeFileURL, NSRunningApplication, NSView, NSWindow,
    NSWindowAnimationBehavior, NSWorkspace, NSWorkspaceWillSleepNotification,
};
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID, AudioObjectPropertyAddress,
    AudioObjectPropertySelector, kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject, kAudioProcessPropertyIsRunningInput,
    kAudioProcessPropertyPID,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFNumberType, CFString, CGPoint, CGRect};
use objc2_core_graphics::{
    CGGetDisplaysWithPoint, CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption,
    kCGNullWindowID, kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerPID,
};
use objc2_foundation::{NSDistributedNotificationCenter, NSNotification, NSOperationQueue, NSString, NSURL};

use crate::{client::*, library::home};

/// The panel's NSWindow. GPUI hands out its NSView; the window is the view's.
pub fn native_window(window: &Window) -> Option<Retained<NSWindow>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return None };
    // SAFETY: GPUI hands out its own live NSView, and this runs on the main thread.
    let view: &NSView = unsafe { appkit.ns_view.cast().as_ref() };
    view.window()
}

/// The display showing the front window of the app with process ID `pid`, so the panel opens on the screen
/// the user works on. None when the app has no window on screen.
pub fn display_of_app(pid: i32) -> Option<u32> {
    let windows = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    )?;
    // Each entry describes one window, front to back.
    for index in 0..windows.count() {
        // SAFETY: the index is in range, every entry is a CFDictionary, and the keys below hold CFNumbers and a
        // rect dictionary.
        unsafe {
            let info: &CFDictionary = &*windows.value_at_index(index).cast();
            let number = |key: &CFString| {
                let value: *const CFNumber = info.value((key as *const CFString).cast()).cast();
                let mut out = 0i32;
                (!value.is_null() && (*value).value(CFNumberType::SInt32Type, (&raw mut out).cast())).then_some(out)
            };
            // Layer 0 holds normal windows, not menus or overlays.
            if number(kCGWindowOwnerPID) != Some(pid) || number(kCGWindowLayer) != Some(0) {
                continue;
            }
            let bounds: *const CFDictionary = info.value((kCGWindowBounds as *const CFString).cast()).cast();
            let mut rect = CGRect::default();
            if bounds.is_null() || !CGRectMakeWithDictionaryRepresentation(Some(&*bounds), &mut rect) {
                return None;
            }
            let center = CGPoint::new(rect.origin.x + rect.size.width / 2., rect.origin.y + rect.size.height / 2.);
            let (mut display, mut found) = (0, 0);
            CGGetDisplaysWithPoint(center, 1, &mut display, &mut found);
            return (found > 0).then_some(display);
        }
    }
    None
}

/// Animates the panel to `height` with its top edge fixed. GPUI's own resize keeps the bottom edge fixed on
/// macOS, which pushes the panel into the menu bar. It runs as a task so AppKit's resize callbacks reach
/// GPUI after the key handler returns, and GPUI draws every step.
pub async fn animate_height(native: Retained<NSWindow>, height: f32, cx: &mut AsyncApp) {
    const STEPS: u32 = 8;
    let start = native.frame();
    let top = start.origin.y + start.size.height;
    let (from, to) = (start.size.height, height as f64);
    for step in 1..=STEPS {
        let t = step as f64 / STEPS as f64;
        let h = from + (to - from) * (1. - (1. - t).powi(3));
        let mut frame = native.frame();
        frame.size.height = h;
        frame.origin.y = top - h;
        native.setFrame_display(frame, true);
        if step < STEPS {
            cx.background_executor().timer(Duration::from_millis(14)).await;
        }
    }
}

// A click on a panel gives it the keys. With `becomesKeyOnlyIfNeeded`, AppKit first asks the clicked
// view's `needsPanelToBecomeKey`. GPUI draws the whole panel in one NSView, so the answer depends on where
// the click is. Controls record their bounds every frame, and clicks on them leave the keys in Rex.

thread_local! {
    static CONTROLS: RefCell<Vec<Bounds<Pixels>>> = const { RefCell::new(Vec::new()) };
}

/// Forgets the controls of the last frame. Called at the start of each frame.
pub fn clear_controls() {
    CONTROLS.with(|controls| controls.borrow_mut().clear());
}

/// Records where a control is in this frame, in GPUI's window coordinates.
pub fn add_control(bounds: Bounds<Pixels>) {
    CONTROLS.with(|controls| controls.borrow_mut().push(bounds));
}

extern "C-unwind" fn needs_panel_to_become_key(this: &AnyObject, _: Sel) -> Bool {
    // SAFETY: AppKit calls this on the main thread, on a GPUIView, which is an NSView.
    let window: Option<Retained<NSWindow>> = unsafe { msg_send![this, window] };
    let Some(window) = window else { return Bool::YES };
    let at = window.mouseLocationOutsideOfEventStream();
    let content = window.contentRectForFrameRect(window.frame());
    // AppKit counts up from the bottom; GPUI down from the top.
    let at = point(px(at.x as f32), px((content.size.height - at.y) as f32));
    let on_control = CONTROLS.with(|controls| controls.borrow().iter().any(|bounds| bounds.contains(&at)));
    Bool::new(!on_control)
}

/// Makes clicks on the panel's controls leave the keys where they are. GPUI registers its view class with
/// the first window, so this has to run after that.
pub fn make_controls_remote(native: &NSWindow) {
    static PATCHED: std::sync::Once = std::sync::Once::new();
    PATCHED.call_once(|| {
        let Some(class) = AnyClass::get(c"GPUIView") else {
            log("no GPUIView class: clicks on the controls will take the keys");
            return;
        };
        // SAFETY: the function has the signature of `- (BOOL)needsPanelToBecomeKey`, and the types string
        // says so ("B" is BOOL on arm64, "c" on Intel).
        unsafe {
            let imp: Imp =
                std::mem::transmute(needs_panel_to_become_key as extern "C-unwind" fn(&AnyObject, Sel) -> Bool);
            let types = if cfg!(target_arch = "aarch64") { c"B@:" } else { c"c@:" };
            let class = class as *const AnyClass as *mut AnyClass;
            if !objc2::ffi::class_addMethod(class, sel!(needsPanelToBecomeKey), imp, types.as_ptr()).as_bool() {
                objc2::ffi::class_replaceMethod(class, sel!(needsPanelToBecomeKey), imp, types.as_ptr());
            }
        }
    });
    // SAFETY: GPUI's PopUp windows are NSPanels.
    let _: () = unsafe { msg_send![native, setBecomesKeyOnlyIfNeeded: true] };
    // Panels hide when their app deactivates by default. This one stays up when Rex gets the keys back.
    native.setHidesOnDeactivate(false);
}

fn this_app() -> Retained<NSApplication> {
    NSApplication::sharedApplication(MainThreadMarker::new().expect("AppKit runs on the main thread"))
}

/// Brings this app to the front on behalf of the app in front, normally Rex, which got the key press.
/// macOS 14 and later ignore a plain `activate` from a background app, but allow activating from the
/// front app.
pub fn come_forward() {
    if let Some(front) = NSWorkspace::sharedWorkspace().frontmostApplication() {
        NSRunningApplication::currentApplication()
            .activateFromApplication_options(&front, NSApplicationActivationOptions::empty());
    }
}

/// Brings this app to the front and gives the panel the keys.
pub fn take_keys(native: &NSWindow) {
    come_forward();
    native.makeKeyAndOrderFront(None);
}

/// Opens macOS's folder chooser at ~/Music with a line saying what to choose, and calls `done` with the
/// chosen folders, or none when cancelled. GPUI's `App::prompt_for_paths` works on every platform but
/// can't show that line, so a Windows build would use it instead.
pub fn choose_music_folders(done: impl FnOnce(Vec<PathBuf>) + 'static) {
    // `openPanel` can return nil despite its nonnull annotation, as GPUI also notes.
    // SAFETY: a class method with no arguments, on the main thread.
    let chooser: Option<Retained<NSOpenPanel>> = unsafe { msg_send![objc2::class!(NSOpenPanel), openPanel] };
    let Some(chooser) = chooser else {
        log("macOS couldn't open the folder chooser");
        return done(Vec::new());
    };
    chooser.setCanChooseDirectories(true);
    chooser.setCanChooseFiles(false);
    chooser.setAllowsMultipleSelection(true);
    chooser.setMessage(Some(&NSString::from_str(
        "Choose the folder where you keep your music. Each folder of songs in it becomes a playlist.",
    )));
    chooser.setPrompt(Some(&NSString::from_str("Use as Music Folder")));
    let music = home().join("Music");
    if music.is_dir()
        && let Some(url) = NSURL::from_directory_path(&music)
    {
        chooser.setDirectoryURL(Some(&url));
    }
    let done = Cell::new(Some(done));
    let asked = chooser.clone();
    let handler = RcBlock::new(move |response: NSModalResponse| {
        let Some(done) = done.take() else { return };
        let folders = if response == NSModalResponseOK {
            asked.URLs().iter().filter_map(|url| url.to_file_path()).collect()
        } else {
            Vec::new()
        };
        done(folders);
    });
    chooser.beginWithCompletionHandler(&handler);
}

pub fn app_is_active() -> bool {
    this_app().isActive()
}

/// Gives the front, and with it the keys, to the app with process ID `pid`.
pub fn give_front_to(pid: i32) {
    let Some(other) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else { return };
    this_app().yieldActivationToApplication(&other);
    other.activateWithOptions(NSApplicationActivationOptions::empty());
}

/// Gives the keys back to Rex after a click gave them to the panel, and leaves the panel up. AppKit says
/// not to call `resignKeyWindow`, but a window that leaves the screen gives up the keys, so the panel
/// leaves and comes straight back without the fade.
pub fn give_keys_back(native: &NSWindow) {
    if !native.isKeyWindow() {
        return;
    }
    let behavior = native.animationBehavior();
    native.setAnimationBehavior(NSWindowAnimationBehavior::None);
    native.orderOut(None);
    native.orderFrontRegardless();
    native.setAnimationBehavior(behavior);
}

/// Hides or shows the panel without closing it and without giving it the keys.
pub fn set_shown(native: &NSWindow, shown: bool) {
    let behavior = native.animationBehavior();
    native.setAnimationBehavior(NSWindowAnimationBehavior::None);
    if shown {
        native.orderFrontRegardless();
    } else {
        native.orderOut(None);
    }
    native.setAnimationBehavior(behavior);
}

thread_local! {
    static DRAG_COUNT: Cell<Option<isize>> = const { Cell::new(None) };
}

/// Whether files are being dragged right now, meaning the mouse button is down and the drag pasteboard got
/// files since it was last up. Dragging from Finder brings Finder to the front, which would otherwise hide
/// the panel before the drop.
pub fn dragging_files() -> bool {
    let pasteboard = NSPasteboard::pasteboardWithName(unsafe { NSPasteboardNameDrag });
    let count = pasteboard.changeCount();
    if NSEvent::pressedMouseButtons() & 1 == 0 {
        DRAG_COUNT.set(Some(count));
        return false;
    }
    let new_drag = DRAG_COUNT.get().is_some_and(|last| last != count);
    new_drag
        && pasteboard.types().is_some_and(|types| types.iter().any(|kind| &*kind == unsafe { NSPasteboardTypeFileURL }))
}

/// The process ID of the app in front, the one with the menu bar.
pub fn frontmost_app() -> Option<i32> {
    NSWorkspace::sharedWorkspace().frontmostApplication().map(|app| app.processIdentifier())
}

/// Calls `pause` with the reason when the screen locks or the Mac goes to sleep.
pub fn watch_lock_and_sleep(pause: impl Fn(&'static str) + Clone + 'static) {
    let queue = NSOperationQueue::mainQueue();
    // macOS has no public notification for the screen locking. This private distributed one is the usual
    // way to watch for it.
    let locked = pause.clone();
    let block = RcBlock::new(move |_: NonNull<NSNotification>| locked("the screen locked"));
    let name = NSString::from_str("com.apple.screenIsLocked");
    let center = NSDistributedNotificationCenter::defaultCenter();
    // SAFETY: the block takes the notification and runs on the main queue.
    let observer =
        unsafe { center.addObserverForName_object_queue_usingBlock(Some(&name), None, Some(&queue), &block) };
    std::mem::forget(observer); // keep watching for the life of the app

    let block = RcBlock::new(move |_: NonNull<NSNotification>| pause("the Mac is going to sleep"));
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: as above; the notification name is AppKit's constant.
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceWillSleepNotification),
            None,
            Some(&queue),
            &block,
        )
    };
    std::mem::forget(observer);
}

/// Whether another app is recording from a microphone, for a call, a voice message or dictation. None when
/// macOS doesn't say. It asks Core Audio about each app that uses audio rather than about the input device,
/// since AirPods are one device for input and output and would count this app's own playing.
pub fn microphone_in_use() -> Option<bool> {
    let own = std::process::id() as i32;
    let apps = audio_objects(kAudioObjectSystemObject as AudioObjectID, kAudioHardwarePropertyProcessObjectList)?;
    Some(apps.into_iter().any(|app| {
        audio_property::<i32>(app, kAudioProcessPropertyPID).is_some_and(|pid| pid != own)
            && audio_property::<u32>(app, kAudioProcessPropertyIsRunningInput).is_some_and(|running| running != 0)
    }))
}

fn audio_address(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// A Core Audio property that holds one number.
fn audio_property<T: Copy + Default>(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Option<T> {
    let mut address = audio_address(selector);
    let mut value = T::default();
    let mut size = size_of::<T>() as u32;
    // SAFETY: the pointers are to locals, and `size` is the size of `value`.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    (status == 0 && size as usize == size_of::<T>()).then_some(value)
}

/// A Core Audio property that holds a list of objects.
fn audio_objects(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Option<Vec<AudioObjectID>> {
    let mut address = audio_address(selector);
    let mut size = 0u32;
    // SAFETY: the pointers are to locals.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(object, NonNull::from(&mut address), 0, ptr::null(), NonNull::from(&mut size))
    };
    if status != 0 {
        return None;
    }
    let mut objects: Vec<AudioObjectID> = vec![0; size as usize / size_of::<AudioObjectID>()];
    // SAFETY: `size` is the size of `objects`' buffer, and Core Audio writes no more than that.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::new(objects.as_mut_ptr())?.cast(),
        )
    };
    if status != 0 {
        return None;
    }
    // The list can shrink between the two calls.
    objects.truncate(size as usize / size_of::<AudioObjectID>());
    Some(objects)
}
