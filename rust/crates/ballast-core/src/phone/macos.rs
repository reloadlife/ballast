//! Phones through ImageCaptureCore. It can reach photos and videos only,
//! and an Android phone is only seen while its USB mode is PTP.
//!
//! The framework answers through the main thread's run loop, so everything
//! here runs on the main thread and turns that loop while it waits.

use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use block2::RcBlock;
use core_foundation::base::TCFType;
use core_foundation::string::{CFString, CFStringRef};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSData, NSDate, NSDefaultRunLoopMode, NSDictionary, NSError, NSNumber, NSRunLoop, NSString, NSURL,
};
use objc2_image_capture_core::{
    ICCameraDevice, ICCameraDeviceCanDeleteOneFile, ICCameraDeviceDelegate, ICCameraFile, ICCameraItem, ICDeleteError,
    ICDeleteResult, ICDeleteSuccessful, ICDevice, ICDeviceBrowser, ICDeviceBrowserDelegate, ICDeviceDelegate,
    ICDeviceLocationTypeMask, ICDeviceTypeMask, ICDownloadSidecarFiles, ICDownloadsDirectoryURL, ICMediaPresentation,
    ICOverwrite, ICSaveAsFilename, ICTransportTypeUSB,
};

use super::{Deletion, Device, Item, Reading, file_name};
use crate::sync::CancelFlag;
use crate::{Error, Result};

/// What the framework said, whichever thread it said it on.
#[derive(Default)]
struct Heard {
    /// The browser has named every phone that was there already.
    enumerated: AtomicBool,
    opened: AtomicBool,
    problem: Mutex<Option<String>>,
    /// The list of photos is complete.
    ready: AtomicBool,
    removed: AtomicBool,
}

define_class!(
    // SAFETY: NSObject has no rules for subclasses, and `Listener` doesn't
    // implement `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "BallastPhoneListener"]
    #[ivars = Arc<Heard>]
    struct Listener;

    unsafe impl NSObjectProtocol for Listener {}

    unsafe impl ICDeviceBrowserDelegate for Listener {
        #[unsafe(method(deviceBrowser:didAddDevice:moreComing:))]
        fn added(&self, _: &ICDeviceBrowser, _: &ICDevice, _: bool) {}

        #[unsafe(method(deviceBrowser:didRemoveDevice:moreGoing:))]
        fn gone(&self, _: &ICDeviceBrowser, _: &ICDevice, _: bool) {}

        #[unsafe(method(deviceBrowserDidEnumerateLocalDevices:))]
        fn enumerated(&self, _: &ICDeviceBrowser) {
            self.ivars().enumerated.store(true, Relaxed);
        }
    }

    unsafe impl ICDeviceDelegate for Listener {
        #[unsafe(method(device:didOpenSessionWithError:))]
        fn opened(&self, _: &ICDevice, error: Option<&NSError>) {
            *self.ivars().problem.lock().unwrap() = error.map(|e| e.localizedDescription().to_string());
            self.ivars().opened.store(true, Relaxed);
        }

        #[unsafe(method(device:didCloseSessionWithError:))]
        fn closed(&self, _: &ICDevice, _: Option<&NSError>) {}

        #[unsafe(method(didRemoveDevice:))]
        fn removed(&self, _: &ICDevice) {
            self.ivars().removed.store(true, Relaxed);
        }
    }

    unsafe impl ICCameraDeviceDelegate for Listener {
        #[unsafe(method(deviceDidBecomeReadyWithCompleteContentCatalog:))]
        fn ready(&self, _: &ICCameraDevice) {
            self.ivars().ready.store(true, Relaxed);
        }

        // Required, and nothing to do: whether the phone is locked is asked
        // while waiting, and the list is read once.
        #[unsafe(method(cameraDevice:didAddItems:))]
        fn items_added(&self, _: &ICCameraDevice, _: &NSArray<ICCameraItem>) {}
        #[unsafe(method(cameraDevice:didRemoveItems:))]
        fn items_removed(&self, _: &ICCameraDevice, _: &NSArray<ICCameraItem>) {}
        #[unsafe(method(cameraDevice:didRenameItems:))]
        fn items_renamed(&self, _: &ICCameraDevice, _: &NSArray<ICCameraItem>) {}
        #[unsafe(method(cameraDevice:didReceiveThumbnail:forItem:error:))]
        fn thumbnail(&self, _: &ICCameraDevice, _: *const AnyObject, _: &ICCameraItem, _: Option<&NSError>) {}
        #[unsafe(method(cameraDevice:didReceiveMetadata:forItem:error:))]
        fn metadata(&self, _: &ICCameraDevice, _: Option<&NSDictionary>, _: &ICCameraItem, _: Option<&NSError>) {}
        #[unsafe(method(cameraDeviceDidChangeCapability:))]
        fn capability(&self, _: &ICCameraDevice) {}
        #[unsafe(method(cameraDevice:didReceivePTPEvent:))]
        fn event(&self, _: &ICCameraDevice, _: &NSData) {}
        #[unsafe(method(cameraDeviceDidRemoveAccessRestriction:))]
        fn unlocked(&self, _: &ICDevice) {}
        #[unsafe(method(cameraDeviceDidEnableAccessRestriction:))]
        fn locked(&self, _: &ICDevice) {}
    }
);

impl Listener {
    fn new(heard: &Arc<Heard>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(heard.clone());
        // SAFETY: NSObject's init takes nothing and returns the object.
        unsafe { msg_send![super(this), init] }
    }
}

/// Lets the framework work for a moment.
fn turn(_main: MainThreadMarker) {
    let until = NSDate::dateWithTimeIntervalSinceNow(0.25);
    // SAFETY: a constant the framework sets before any code runs.
    let mode = unsafe { NSDefaultRunLoopMode };
    if !NSRunLoop::mainRunLoop().runMode_beforeDate(mode, &until) {
        // Nothing to wait for yet: it came straight back.
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn main_thread() -> Result<MainThreadMarker> {
    MainThreadMarker::new().ok_or_else(|| Error::other("Phones can only be read from the main thread."))
}

/// Phones on a cable now. Nothing is asked of them yet.
pub fn connected() -> Result<Vec<CablePhone>> {
    let main = main_thread()?;
    let heard = Arc::new(Heard::default());
    let listener = Listener::new(&heard);
    let mask = ICDeviceTypeMask(ICDeviceTypeMask::Camera.0 | ICDeviceLocationTypeMask::Local.0);
    // SAFETY: on the main thread, and the listener outlives the browser's
    // use of it: `CablePhone` keeps both.
    let browser = unsafe {
        let browser = ICDeviceBrowser::new();
        browser.setDelegate(Some(ProtocolObject::from_ref(&*listener)));
        browser.setBrowsedDeviceTypeMask(mask);
        browser.start();
        browser
    };
    let start = Instant::now();
    while !heard.enumerated.load(Relaxed) && start.elapsed() < Duration::from_secs(5) {
        turn(main);
    }
    let browser = Browser { browser, _listener: listener };
    let browser = std::rc::Rc::new(browser);
    // SAFETY: a plain question on the main thread.
    let devices = unsafe { browser.browser.devices() }.map(|d| d.to_vec()).unwrap_or_default();
    let cameras = devices.into_iter().filter_map(|d| d.downcast::<ICCameraDevice>().ok());
    Ok(cameras.filter(is_phone).map(|c| CablePhone::new(c, browser.clone())).collect())
}

/// Stops looking for phones once the last one found is let go.
struct Browser {
    browser: Retained<ICDeviceBrowser>,
    _listener: Retained<Listener>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        // SAFETY: on the thread it was started on: phones can't leave it.
        unsafe {
            self.browser.setDelegate(None);
            self.browser.stop();
        }
    }
}

/// Memory cards are cameras too, but not on USB's camera protocol. A digital
/// camera on USB counts as a phone: nothing tells it from an Android.
fn is_phone(camera: &Retained<ICCameraDevice>) -> bool {
    // SAFETY: plain questions, and a constant.
    let (transport, usb) = unsafe { (camera.transportType(), ICTransportTypeUSB) };
    transport.is_some_and(|t| *t == *usb) || is_apple(camera)
}

fn is_apple(camera: &ICCameraDevice) -> bool {
    // SAFETY: plain questions.
    let names = unsafe { [camera.productKind(), camera.name()] };
    let names = names.into_iter().flatten().map(|n| n.to_string().to_lowercase());
    names.into_iter().any(|n| ["iphone", "ipad", "ipod"].iter().any(|a| n.contains(a)))
}

/// A phone on a cable.
pub struct CablePhone {
    camera: Retained<ICCameraDevice>,
    listener: Retained<Listener>,
    heard: Arc<Heard>,
    files: HashMap<String, Retained<ICCameraFile>>,
    _browser: std::rc::Rc<Browser>,
}

impl Drop for CablePhone {
    fn drop(&mut self) {
        // SAFETY: on the main thread, which these objects can't leave.
        unsafe {
            self.camera.setDelegate(None);
            if self.camera.hasOpenSession() {
                self.camera.requestCloseSession();
            }
        }
    }
}

impl CablePhone {
    fn new(camera: Retained<ICCameraDevice>, browser: std::rc::Rc<Browser>) -> Self {
        let heard = Arc::new(Heard::default());
        let listener = Listener::new(&heard);
        Self { camera, listener, heard, files: HashMap::new(), _browser: browser }
    }

    pub fn name(&self) -> String {
        // SAFETY: a plain question.
        let name = unsafe { self.camera.name() }.map(|n| n.to_string().trim().to_owned());
        let fallback = || if is_apple(&self.camera) { "iPhone".into() } else { "Phone".into() };
        name.filter(|n| !n.is_empty()).unwrap_or_else(fallback)
    }

    /// Off while iCloud Photos is on: the phone then refuses deletions.
    pub fn can_delete(&self) -> bool {
        // SAFETY: plain questions, and a constant.
        unsafe {
            !self.camera.isLocked() && self.camera.capabilities().iter().any(|c| *c == *ICCameraDeviceCanDeleteOneFile)
        }
    }

    /// Why nothing can be deleted from it, for a person to read.
    pub fn why_not_delete(&self) -> Option<String> {
        (!self.can_delete()).then(|| {
            if self.uses_icloud_photos() == Some(true) {
                "iCloud Photos is on, so this phone only lets photos be copied. Delete them on the phone.".into()
            } else {
                super::ONLY_COPIES.into()
            }
        })
    }

    /// None where it can't be known.
    pub fn uses_icloud_photos(&self) -> Option<bool> {
        // SAFETY: a plain question.
        Some(unsafe { self.camera.iCloudPhotosEnabled() })
    }

    fn is_locked(&self) -> bool {
        // SAFETY: a plain question.
        unsafe { self.camera.isAccessRestrictedAppleDevice() }
    }

    fn gone(&self) -> Result<()> {
        if self.heard.removed.load(Relaxed) {
            return Err(Error::other(format!("{} was disconnected", self.name())));
        }
        Ok(())
    }

    /// Everything on it. The phone asks its owner to trust this Mac the
    /// first time; `patience` is how long to wait for that, or for it to be
    /// unlocked.
    pub fn read(
        &mut self,
        patience: Duration,
        cancel: &CancelFlag,
        mut progress: impl FnMut(Reading),
    ) -> Result<Vec<Item>> {
        let main = main_thread()?;
        // SAFETY: on the main thread; the listener lives as long as `self`,
        // which takes itself off the camera when it goes.
        unsafe {
            self.camera.setDelegate(Some(ProtocolObject::from_ref(&*self.listener)));
            self.camera.requestOpenSession();
        }
        let mut moved = Instant::now();
        let mut asked = Instant::now();
        let mut last = None;
        while !self.heard.ready.load(Relaxed) {
            turn(main);
            self.gone()?;
            if cancel.is_set() {
                return Err(Error::Cancelled);
            }
            let is_locked = self.is_locked();
            // macOS doesn't say when a phone that was locked at first is
            // unlocked, and what it said while locked no longer counts.
            // Opening the session again makes it look.
            let was_locked = last == Some(Reading::Locked);
            if (is_locked && asked.elapsed() > Duration::from_secs(3)) || (was_locked && !is_locked) {
                asked = Instant::now();
                self.reopen(main);
            }
            let now = if is_locked {
                Reading::Locked
            } else {
                let problem = self.heard.problem.lock().unwrap().clone();
                if let Some(problem) = problem.filter(|_| self.heard.opened.load(Relaxed)) {
                    return Err(Error::other(format!("{} couldn't be read: {problem}", self.name())));
                }
                // SAFETY: a plain question.
                Reading::Percent(unsafe { self.camera.contentCatalogPercentCompleted() })
            };
            if last != Some(now) {
                (last, moved) = (Some(now), Instant::now());
                progress(now);
            }
            if moved.elapsed() > patience {
                return Err(Error::other(if now == Reading::Locked {
                    format!("{0} is locked. Unlock it, tap Trust if it asks, and try again.", self.name())
                } else {
                    format!("{} stopped answering. Unplug it, plug it in again and try once more.", self.name())
                }));
            }
        }
        Ok(self.list())
    }

    fn reopen(&self, main: MainThreadMarker) {
        self.heard.opened.store(false, Relaxed);
        *self.heard.problem.lock().unwrap() = None;
        let (sender, closed) = channel();
        let done = RcBlock::new(move |_: *mut NSError| {
            let _ = sender.send(());
        });
        // SAFETY: the block may run on any thread: it only sends.
        unsafe { self.camera.requestCloseSessionWithOptions_completion(None, &done) };
        let start = Instant::now();
        while closed.try_recv() == Err(TryRecvError::Empty) && start.elapsed() < Duration::from_secs(3) {
            turn(main);
        }
        // SAFETY: on the main thread.
        unsafe { self.camera.requestOpenSession() };
    }

    fn list(&mut self) -> Vec<Item> {
        self.files.clear();
        let mut items = Vec::new();
        // SAFETY: plain questions on the main thread. Originals, not JPEG
        // conversions, so sizes match what's copied.
        unsafe {
            self.camera.setMediaPresentation(ICMediaPresentation::OriginalAssets);
            for item in self.camera.mediaFiles().map(|f| f.to_vec()).unwrap_or_default() {
                let Some(file) = item.downcast::<ICCameraFile>().ok().filter(|f| !f.isLocked()) else { continue };
                // Handles can't be ids: an iPhone gives every photo the same.
                let id = (items.len() + 1).to_string();
                let text = |t: Option<Retained<NSString>>| t.map(|t| t.to_string()).filter(|t| !t.is_empty());
                items.push(Item {
                    name: text(file.originalFilename()).or_else(|| text(file.name())).unwrap_or("Untitled".into()),
                    bytes: file.fileSize(),
                    date: file
                        .exifCreationDate()
                        .or_else(|| file.creationDate())
                        .map(|d| d.timeIntervalSince1970() as i64),
                    is_video: text(file.UTI()).map_or(file.duration() > 0.0, |t| is_movie(&t)),
                    burst: text(file.burstUUID()),
                    is_burst_pick: file.burstPicked() || file.burstFavorite() || file.firstPicked(),
                    is_screenshot: None,
                    id: id.clone(),
                });
                self.files.insert(id, file);
            }
        }
        items
    }

    /// An answer that comes later, unless the phone is unplugged first.
    fn wait<T>(&self, main: MainThreadMarker, answer: &Receiver<Result<T, String>>) -> Result<T> {
        loop {
            match answer.try_recv() {
                Ok(answer) => return answer.map_err(Error::other),
                Err(TryRecvError::Disconnected) => return Err(Error::other("The phone gave no answer")),
                Err(TryRecvError::Empty) => {}
            }
            self.gone()?;
            turn(main);
        }
    }
}

impl Device for CablePhone {
    fn copy(&mut self, id: &str, folder: &str) -> Result<String> {
        let main = main_thread()?;
        let file = self.files.get(id).ok_or_else(|| Error::other(format!("It's no longer on {}", self.name())))?;
        // SAFETY: plain questions.
        let claimed = unsafe { file.originalFilename().or_else(|| file.name()) }.map(|n| n.to_string());
        let name = NSString::from_str(&file_name(claimed.as_deref(), &format!("Photo {id}")));
        let directory = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(folder), true);
        let (yes, no) = (NSNumber::new_bool(true), NSNumber::new_bool(false));
        // SAFETY: constants of the framework, each with the type it expects.
        let options = unsafe {
            NSDictionary::<NSString, AnyObject>::from_slices(
                &[ICDownloadsDirectoryURL, ICSaveAsFilename, ICOverwrite, ICDownloadSidecarFiles],
                &[&directory as &AnyObject, &name, &no, &yes],
            )
        };
        let (sender, answer) = channel();
        let done = RcBlock::new(move |name: *mut NSString, error: *mut NSError| {
            // SAFETY: null or an object that lives through this call.
            let (name, error) = unsafe { (name.as_ref(), error.as_ref()) };
            let _ = sender.send(match (name, error) {
                (Some(name), None) => Ok(name.to_string()),
                (_, Some(error)) => Err(error.localizedDescription().to_string()),
                (None, None) => Err("It couldn't be copied".into()),
            });
        });
        // SAFETY: the block may run on any thread: it only sends.
        unsafe { file.requestDownloadWithOptions_completion(Some(&options), &done) };
        let saved = self.wait(main, &answer)?;
        // The name it was saved under, as one name again: with none that's
        // usable, the folder itself, which no caller takes for a copy.
        let saved = file_name(saved.rsplit('/').next(), "");
        Ok(if saved.is_empty() { folder.to_owned() } else { crate::paths::join(folder, &saved) })
    }

    fn delete(&mut self, ids: &[String]) -> Result<Deletion> {
        // When the phone is unplugged, nobody knows how far it got with these.
        const AT_ONCE: usize = 20;
        let main = main_thread()?;
        if !self.can_delete() {
            return Err(Error::other(format!("{} doesn't let this Mac delete photos", self.name())));
        }
        let mut deletion = Deletion::default();
        for some in ids.chunks(AT_ONCE) {
            if let Err(error) = self.gone() {
                deletion.problem.get_or_insert(error.to_string());
                break;
            }
            match self.delete_some(main, some) {
                Ok((gone, problem)) => {
                    deletion.gone.extend(gone);
                    deletion.problem = deletion.problem.or(problem);
                }
                Err(error) => {
                    deletion.unknown.extend(some.iter().filter(|id| self.files.contains_key(*id)).cloned());
                    deletion.problem = Some(format!("{error}. Look on it for what's gone."));
                    break;
                }
            }
        }
        self.files.retain(|id, _| !deletion.gone.contains(id));
        Ok(deletion)
    }
}

impl CablePhone {
    /// The ones that are gone, and why others aren't. An error means that no
    /// answer came.
    fn delete_some(&self, main: MainThreadMarker, ids: &[String]) -> Result<(Vec<String>, Option<String>)> {
        let targets: Vec<(&String, &Retained<ICCameraFile>)> =
            ids.iter().filter_map(|id| Some((id, self.files.get(id)?))).collect();
        let items: Vec<&ICCameraItem> = targets.iter().map(|(_, file)| &****file).collect();
        let items = NSArray::from_slice(&items);
        let (sender, answer) = channel();
        type Results = NSDictionary<ICDeleteResult, NSArray<ICCameraItem>>;
        let done = RcBlock::new(move |results: NonNull<Results>, error: *mut NSError| {
            // SAFETY: both live through this call; the key is a constant.
            let (gone, error) = unsafe { (results.as_ref().objectForKey(ICDeleteSuccessful), error.as_ref()) };
            // Told apart by which object they are: only addresses leave here.
            let gone: Vec<usize> = gone.map(|g| g.iter().map(|i| address(&i)).collect()).unwrap_or_default();
            let _ = sender.send(Ok((gone, error.map(|e| e.localizedDescription().to_string()))));
        });
        let failed = RcBlock::new(|_: NonNull<NSDictionary<ICDeleteError, ICCameraItem>>| {});
        // SAFETY: the blocks may run on any thread: one sends, one is empty.
        unsafe { self.camera.requestDeleteFiles_deleteFailed_completion(&items, &failed, &done) };
        let (gone, problem) = self.wait(main, &answer)?;
        let gone = targets.iter().filter(|(_, f)| gone.contains(&address(f))).map(|(id, _)| (*id).clone()).collect();
        Ok((gone, problem))
    }
}

fn address(item: &ICCameraItem) -> usize {
    std::ptr::from_ref(item) as usize
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn UTTypeConformsTo(kind: CFStringRef, to: CFStringRef) -> u8;
}

fn is_movie(kind: &str) -> bool {
    let (kind, movie) = (CFString::new(kind), CFString::from_static_string("public.movie"));
    // SAFETY: two strings that live through the call.
    unsafe { UTTypeConformsTo(kind.as_concrete_TypeRef(), movie.as_concrete_TypeRef()) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Making one checks that every method the protocols require is there.
    #[test]
    fn the_listener_answers_all_it_must() {
        let heard = Arc::new(Heard::default());
        let listener = Listener::new(&heard);
        assert!(listener.isKindOfClass(objc2::class!(NSObject)));
    }

    #[test]
    fn movies_are_told_from_photos() {
        assert!(is_movie("com.apple.quicktime-movie") && is_movie("public.mpeg-4"));
        assert!(!is_movie("public.heic") && !is_movie("public.jpeg"));
    }

    #[test]
    fn only_the_main_thread_may_ask() {
        // Tests run on threads of their own.
        assert!(connected().is_err());
    }
}
