//! Receive Finder's open-documents events without replacing CPUI's application delegate.
use anyhow::{Context, Result, ensure};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_core_services::{kAEOpenDocuments, kCoreEventClass, keyDirectObject};
use objc2_foundation::{
    MainThreadMarker, NSAppleEventDescriptor as Descriptor, NSAppleEventManager as Manager,
    NSAppleEventManagerWillProcessFirstEventNotification, NSNotification, NSNotificationCenter,
    NSObject, NSURL,
};
use std::{cell::RefCell, path::PathBuf};

const MAX_FILES: usize = 16;

#[derive(Default)]
struct Inbox {
    files: Vec<PathBuf>,
    error: Option<anyhow::Error>,
    waker: Option<cpui::Waker>,
}

define_class!(
    // SAFETY: NSObject has no extra subclass invariants. AppKit dispatches these events
    // on the main thread, where the handler is created and unregistered.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Inbox>]
    #[name = "OpenDesignDocumentReceiver"]
    struct Receiver;

    impl Receiver {
        #[unsafe(method(prepareOpenDocuments:))]
        fn prepare(&self, _notification: &NSNotification) {
            // SAFETY: openDocuments:reply: below has the two descriptor arguments required
            // by the Apple event manager. Install after AppKit's own default handlers.
            unsafe {
                Manager::sharedAppleEventManager().setEventHandler_andSelector_forEventClass_andEventID(
                    self, sel!(openDocuments:reply:), kCoreEventClass, kAEOpenDocuments,
                );
            }
        }

        #[unsafe(method(openDocuments:reply:))]
        fn open(&self, event: &Descriptor, _reply: Option<&Descriptor>) {
            let result = documents(event);
            let mut inbox = self.ivars().borrow_mut();
            match result {
                Ok(paths) if paths.len() + inbox.files.len() <= MAX_FILES => inbox.files.extend(paths),
                Ok(_) => inbox.error = Some(anyhow::anyhow!("待打开的作品过多，请分批打开")),
                Err(e) => inbox.error = Some(e),
            }
            let wake = inbox.waker.clone();
            drop(inbox);
            if let Some(waker) = wake {
                waker.wake();
            }
        }
    }
);

pub(super) struct Finder(Retained<Receiver>);

impl Finder {
    pub(super) fn install() -> Result<Self> {
        let mtm = MainThreadMarker::new().context("Finder 事件必须在主线程注册")?;
        let receiver = Receiver::alloc(mtm).set_ivars(RefCell::default());
        // SAFETY: init is NSObject's initializer. The notification selector takes a single
        // NSNotification and the retained receiver outlives both registrations.
        unsafe {
            let receiver: Retained<Receiver> = msg_send![super(receiver), init];
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &receiver,
                sel!(prepareOpenDocuments:),
                Some(NSAppleEventManagerWillProcessFirstEventNotification),
                None,
            );
            Ok(Self(receiver))
        }
    }

    pub(super) fn take(&self, ui: &cpui::Ui<'_>) -> (Vec<PathBuf>, Option<anyhow::Error>) {
        let mut inbox = self.0.ivars().borrow_mut();
        inbox.waker.get_or_insert_with(|| ui.waker());
        (std::mem::take(&mut inbox.files), inbox.error.take())
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // SAFETY: this is the retained observer passed to addObserver above.
        unsafe {
            NSNotificationCenter::defaultCenter().removeObserver(&self.0);
        }
        Manager::sharedAppleEventManager()
            .removeEventHandlerForEventClass_andEventID(kCoreEventClass, kAEOpenDocuments);
    }
}

fn documents(event: &Descriptor) -> Result<Vec<PathBuf>> {
    let list = event
        .paramDescriptorForKeyword(keyDirectObject)
        .context("缺少作品文件")?;
    let count = list.numberOfItems();
    ensure!(
        (1..=MAX_FILES as isize).contains(&count),
        "请一次打开 1 到 {MAX_FILES} 份作品"
    );
    (1..=count)
        .map(|index| {
            let url = list
                .descriptorAtIndex(index)
                .and_then(|item| item.fileURLValue())
                .context("无效的作品地址")?;
            local_design(&url)
        })
        .collect()
}

fn local_design(url: &NSURL) -> Result<PathBuf> {
    ensure!(
        url.isFileURL()
            && url
                .host()
                .is_none_or(|h| h.is_empty() || h.to_string().eq_ignore_ascii_case("localhost")),
        "仅支持本地作品"
    );
    let path = url.to_file_path().context("无法读取作品路径")?;
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("opendesign")),
        "请选择 .opendesign 作品"
    );
    Ok(path)
}

impl super::Workbench {
    pub(super) fn finder_events(&mut self, ui: &mut cpui::Ui<'_>) {
        let Some(finder) = &self.finder else { return };
        let (files, error) = finder.take(ui);
        if files.is_empty() && error.is_none() {
            return;
        }
        if self.presentation.is_some() {
            self.exit_presentation(ui);
        }
        if !files.is_empty() {
            self.panels.settings = None;
        }
        if let Some(err) = error {
            self.notice = err.to_string();
        }
        for path in files {
            self.send(ui, application::Command::Import(path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::NSString;

    #[test]
    fn accepts_local_files_only_and_preserves_unicode() {
        let path = std::path::Path::new("/tmp/图标 #1.OPENDESIGN");
        assert_eq!(
            local_design(&NSURL::from_file_path(path).unwrap()).unwrap(),
            path
        );
        for uri in [
            "https://example.org/test.opendesign",
            "file://example.org/test.opendesign",
            "file:///tmp/other.txt",
        ] {
            let url = NSURL::URLWithString(&NSString::from_str(uri)).unwrap();
            assert!(local_design(&url).is_err());
        }
    }

    #[test]
    fn bounded_file_lists_keep_order_and_reject_invalid_members() {
        let list = Descriptor::listDescriptor();
        let event =
            Descriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
                kCoreEventClass,
                kAEOpenDocuments,
                Some(&Descriptor::currentProcessDescriptor()),
                -1,
                0,
            );
        let insert = |name: &str| {
            let url = NSURL::from_file_path(name).unwrap();
            list.insertDescriptor_atIndex(&Descriptor::descriptorWithFileURL(&url), 0);
            event.setParamDescriptor_forKeyword(&list, keyDirectObject);
        };
        assert!(documents(&event).is_err());
        insert("/tmp/a.opendesign");
        insert("/tmp/b.opendesign");
        assert_eq!(
            documents(&event).unwrap(),
            [
                PathBuf::from("/tmp/a.opendesign"),
                PathBuf::from("/tmp/b.opendesign")
            ]
        );
        insert("/tmp/unrelated.txt");
        assert!(documents(&event).is_err());
        list.removeDescriptorAtIndex(3);
        for _ in 2..MAX_FILES {
            insert("/tmp/c.opendesign");
        }
        assert_eq!(documents(&event).unwrap().len(), MAX_FILES);
        insert("/tmp/extra.opendesign");
        assert!(documents(&event).is_err());
    }
}
