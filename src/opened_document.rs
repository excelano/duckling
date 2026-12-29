//! The documents macOS was asked to open, which do not arrive as arguments.
//
// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)
//
//! Linux and Windows hand the files a person chose under Open With to this
//! application as arguments, which is what `main` reads. macOS launches the
//! application with none and then sends the files as an Apple Event. With
//! nothing listening, `AppKit` refuses the event and Finder reports that
//! Duckling cannot open files in that format. This module listens.
//!
//! **This is the one place in this application that writes `unsafe`**, and
//! `main.rs` carries the `allow` that permits it. It is slipcase-desktop's
//! `opened_document.rs` with the class renamed and every file of an event kept
//! rather than the first, because Duckling has a queue to put them in. The
//! measurements below were made there.
//!
//! It handles the event rather than replacing the application delegate.
//! `NSApplication` has exactly one delegate, winit sets its own inside
//! `EventLoop::new` and depends on it for startup, and there is no point in
//! the sequence where this code holds control in between. `NSAppleEventManager`
//! is additive: registering here displaces nothing of winit's.

use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::{Mutex, OnceLock};

use eframe::egui;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, AnyThread};
use objc2_app_kit::NSApplicationWillFinishLaunchingNotification;
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter, NSString,
    NSURL,
};

// Four-character codes, which are what the Apple Event world names things
// with. Spelled from their bytes rather than as hexadecimal so that the name
// and the number cannot drift apart: `kCoreEventClass` really is the four
// characters `aevt`. They are `FourCharCode`, which is `u32`, big-endian.
const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
const OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const FILE_URL: u32 = u32::from_be_bytes(*b"furl");

/// The documents macOS has asked for, waiting to be picked up by the window.
static ARRIVED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// How to wake the window when a document arrives.
///
/// egui draws when something happens, and an Apple Event is not something that
/// happens to egui: without this the document would sit in `ARRIVED` until a
/// person moved the mouse over a window they had not asked to be looking at.
static WAKE: OnceLock<egui::Context> = OnceLock::new();

define_class!(
    // SAFETY:
    // - `NSObject` has no subclassing requirements.
    // - This type does not implement `Drop`.
    #[unsafe(super(NSObject))]
    // Named, because the Apple Event manager is told about it by selector and
    // a class with a generated name is harder to recognise in a crash report.
    #[name = "DucklingOpenDocuments"]
    struct Handler;

    impl Handler {
        // SAFETY: the signature is the one the Apple Event manager calls this
        // selector with, an event and a reply, both descriptors.
        #[unsafe(method(handleOpenDocuments:withReplyEvent:))]
        fn handle_open_documents(
            &self,
            event: &NSAppleEventDescriptor,
            _reply: &NSAppleEventDescriptor,
        ) {
            if let Ok(mut arrived) = ARRIVED.lock() {
                arrived.extend(paths(event));
            }
            if let Some(context) = WAKE.get() {
                context.request_repaint();
            }
        }
    }

    unsafe impl NSObjectProtocol for Handler {}
);

/// The documents in an open-documents event, as paths.
///
/// The direct object is a list of one descriptor per document, indexed from
/// one rather than zero. Each is coerced to `typeFileURL` and read as the bytes
/// of a URL, which is the shape Apple documents; a path is not taken from the
/// descriptor directly, because what it holds is an alias or a bookmark as
/// often as anything a path could be read out of. `NSURL` then does the
/// percent-decoding, so a document with a space in its name arrives with the
/// space rather than with `%20`.
fn paths(event: &NSAppleEventDescriptor) -> Vec<PathBuf> {
    let Some(list) = event.paramDescriptorForKeyword(DIRECT_OBJECT) else {
        return Vec::new();
    };
    (1..=list.numberOfItems())
        .filter_map(|index| {
            let url = list
                .descriptorAtIndex(index)?
                .coerceToDescriptorType(FILE_URL)?;
            let text = String::from_utf8(url.data().to_vec()).ok()?;
            let path = NSURL::URLWithString(&NSString::from_str(&text))?.path()?;
            Some(PathBuf::from(path.to_string()))
        })
        .collect()
}

/// Start listening for documents macOS asks this application to open.
///
/// Called once, before `eframe` runs. What this actually registers is a
/// notification observer; the Apple Event handler goes on at
/// `applicationWillFinishLaunching:`, which is the only moment that works and
/// was found by measuring the two that do not. Registering **before**
/// `NSApplication` exists is overwritten: `AppKit` installs its own handler
/// for this event while starting up, and its handler is the one that refuses
/// the document. Registering **after** `eframe`'s creation closure is too late
/// for the launch itself: a document double-clicked into a running window
/// arrived and the one that started the process did not, because `AppKit` had
/// already dispatched and refused it. Between them is
/// `applicationWillFinishLaunching:`, which is where Apple's own documentation
/// says to install Apple Event handlers, and it is right.
pub fn watch() {
    let block = RcBlock::new(|_notification: NonNull<NSNotification>| {
        register();
    });

    // SAFETY: the name is `AppKit`'s own constant, no object filters the
    // notification, and `None` for the queue means the block runs on the
    // thread that posted it, which is the main thread. The block outlives the
    // call because `RcBlock` is copied by the observer.
    unsafe {
        let observer = NSNotificationCenter::defaultCenter()
            .addObserverForName_object_queue_usingBlock(
                Some(NSApplicationWillFinishLaunchingNotification),
                None,
                None,
                &block,
            );
        // The observer is the process's for as long as the process lasts, and
        // releasing it would unregister the only thing that installs the
        // handler.
        std::mem::forget(observer);
    }
}

/// Put the handler on, at the moment `watch` arranged for.
fn register() {
    let manager = NSAppleEventManager::sharedAppleEventManager();
    let handler: Retained<Handler> = unsafe { msg_send![Handler::alloc(), init] };

    // SAFETY: the handler is the class defined above, and the selector is the
    // method defined on it, whose signature is the one this call promises.
    unsafe {
        let object: &AnyObject = &handler;
        manager.setEventHandler_andSelector_forEventClass_andEventID(
            object,
            sel!(handleOpenDocuments:withReplyEvent:),
            CORE_EVENT_CLASS,
            OPEN_DOCUMENTS,
        );
    }

    // The Apple Event manager does not retain a handler, so dropping this one
    // would leave it holding a dangling pointer and the first double-clicked
    // document would be the last thing this process did. It lives as long as
    // the process, which is exactly how long the registration lasts.
    std::mem::forget(handler);
}

/// How to wake the window, once there is a window to wake.
///
/// Separate from `watch` because the handler has to be installed before
/// `eframe` runs and the context does not exist until after. A document that
/// arrives in between is not lost: it waits in `ARRIVED`, and the first frame
/// draws anyway.
pub fn wake_with(context: &egui::Context) {
    let _ = WAKE.set(context.clone());
}

/// The documents macOS asked for since this was last called.
///
/// Taken rather than read, so that one event queues its files once.
#[must_use]
pub fn taken() -> Vec<PathBuf> {
    ARRIVED
        .lock()
        .map(|mut arrived| std::mem::take(&mut *arrived))
        .unwrap_or_default()
}
