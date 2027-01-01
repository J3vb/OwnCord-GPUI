// Modified for OwnCord-GPUI (see patches/README.md): this file is ours.
//! Choosing photos and files, saving a file, and showing a saved one.
//!
//! What is chosen is copied into the app's own temporary folder, so the paths
//! handed out stay readable. Saving has no dialog: a file goes into the app's
//! Documents folder, which the Files app shows.

use anyhow::{Result, anyhow};
use block2::RcBlock;
use futures::channel::oneshot;
use gpui::PathPromptOptions;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, extern_class, extern_methods,
    extern_protocol, msg_send,
    rc::{Allocated, Retained},
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSHomeDirectory, NSItemProvider, NSString, NSURL,
};
use objc2_photos_ui::{
    PHPickerConfiguration, PHPickerConfigurationAssetRepresentationMode, PHPickerFilter,
    PHPickerResult,
};
use objc2_ui_kit::{
    UIAdaptivePresentationControllerDelegate, UIAlertAction, UIAlertActionStyle, UIAlertController,
    UIAlertControllerStyle, UIApplication, UIDevice, UIDocumentInteractionController,
    UIDocumentInteractionControllerDelegate, UIDocumentPickerDelegate,
    UIDocumentPickerViewController, UIPresentationController, UIResponder, UIUserInterfaceIdiom,
    UIViewController,
};
use objc2_uniform_type_identifiers::UTTypeData;
use parking_lot::Mutex;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::{Path, PathBuf},
    ptr::NonNull,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

/// The folder of chosen photos, in the temporary folder of the app.
const PICKED: &str = "picked";

type Answer = oneshot::Sender<Result<Option<Vec<PathBuf>>>>;

/// What UIKit refers to weakly and has to stay while it is on screen.
#[derive(Default)]
pub(super) struct Pickers {
    picking: RefCell<Option<Retained<PickerDelegate>>>,
    preview: RefCell<
        Option<(
            Retained<UIDocumentInteractionController>,
            Retained<PreviewDelegate>,
        )>,
    >,
    saves: RefCell<HashSet<PathBuf>>,
}

impl Pickers {
    /// Call it at the start of the app: it deletes the copies of chosen files
    /// that an earlier run left.
    pub(super) fn new() -> Self {
        let temporary = std::env::temp_dir();
        for entry in std::fs::read_dir(&temporary)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            // iOS puts copies into `<id of the app>-Inbox`.
            if name == PICKED || name.to_string_lossy().ends_with("-Inbox") {
                std::fs::remove_dir_all(entry.path()).ok();
            }
        }
        Self::default()
    }

    /// Asks where to choose from, then shows that picker over `over`.
    pub(super) fn prompt_for_paths(
        self: &Rc<Self>,
        over: Option<Retained<UIViewController>>,
        options: PathPromptOptions,
    ) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> {
        let (answer, chosen) = oneshot::channel();
        if !options.files {
            give(answer, Err(anyhow!("a folder cannot be chosen on iOS")));
            return chosen;
        }
        let Some(over) = over else {
            give(
                answer,
                Err(anyhow!("there is no window to choose files in")),
            );
            return chosen;
        };
        if over.presentedViewController().is_some() {
            // A picker is open already, or on its way out.
            give(answer, Ok(None));
            return chosen;
        }
        let mtm = over.mtm();
        let answer = Rc::new(Cell::new(Some(answer)));
        let multiple = options.multiple;
        // An action sheet needs a place to point at on an iPad.
        let style =
            if UIDevice::currentDevice(mtm).userInterfaceIdiom() == UIUserInterfaceIdiom::Pad {
                UIAlertControllerStyle::Alert
            } else {
                UIAlertControllerStyle::ActionSheet
            };
        let sheet = UIAlertController::alertControllerWithTitle_message_preferredStyle(
            None, None, style, mtm,
        );
        let add = |title: &str, style, run: Box<dyn Fn(Answer)>| {
            let answer = answer.clone();
            let handler = RcBlock::new(move |_: NonNull<UIAlertAction>| {
                if let Some(answer) = answer.take() {
                    run(answer);
                }
            });
            sheet.addAction(&UIAlertAction::actionWithTitle_style_handler(
                Some(&NSString::from_str(title)),
                style,
                Some(&handler),
                mtm,
            ));
        };
        let (pickers, from) = (self.clone(), over.clone());
        add(
            "Photo Library",
            UIAlertActionStyle::Default,
            Box::new(move |answer| pickers.pick_photos(&from, multiple, answer)),
        );
        let (pickers, from) = (self.clone(), over.clone());
        add(
            "Choose File",
            UIAlertActionStyle::Default,
            Box::new(move |answer| pickers.pick_files(&from, multiple, answer)),
        );
        add(
            "Cancel",
            UIAlertActionStyle::Cancel,
            Box::new(|answer| give(answer, Ok(None))),
        );
        over.presentViewController_animated_completion(&sheet, true, None);
        chosen
    }

    fn pick_photos(&self, over: &UIViewController, multiple: bool, answer: Answer) {
        let mtm = over.mtm();
        let delegate = PickerDelegate::new(answer, mtm);
        // SAFETY: plain setters on objects made here; 0 means any number, and
        // the picker keeps its own copy of the configuration.
        let picker = unsafe {
            let configuration = PHPickerConfiguration::new();
            configuration.setSelectionLimit(if multiple { 0 } else { 1 });
            configuration.setPreferredAssetRepresentationMode(
                PHPickerConfigurationAssetRepresentationMode::Compatible,
            );
            configuration.setFilter(Some(&PHPickerFilter::anyFilterMatchingSubfilters(
                &NSArray::from_retained_slice(&[
                    PHPickerFilter::imagesFilter(),
                    PHPickerFilter::videosFilter(),
                ]),
            )));
            let picker = PHPickerViewController::init_with_configuration(
                PHPickerViewController::alloc(mtm),
                &configuration,
            );
            picker.set_delegate(Some(ProtocolObject::from_ref(&*delegate)));
            // Swiping the picker away is told to this one only.
            if let Some(presentation) = picker.presentationController() {
                presentation.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            }
            picker
        };
        self.picking.replace(Some(delegate));
        over.presentViewController_animated_completion(&picker, true, None);
    }

    fn pick_files(&self, over: &UIViewController, multiple: bool, answer: Answer) {
        let mtm = over.mtm();
        let delegate = PickerDelegate::new(answer, mtm);
        // SAFETY: a constant of the framework, set before any code runs.
        let files = unsafe { UTTypeData };
        let picker = UIDocumentPickerViewController::initForOpeningContentTypes_asCopy(
            UIDocumentPickerViewController::alloc(mtm),
            &NSArray::from_slice(&[files]),
            true,
        );
        picker.setAllowsMultipleSelection(multiple);
        picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        self.picking.replace(Some(delegate));
        over.presentViewController_animated_completion(&picker, true, None);
    }

    /// A free name in the Documents folder. Names given out before count as
    /// taken: a download writes its file only when it is done.
    pub(super) fn prompt_for_new_path(
        &self,
        suggested: Option<&str>,
    ) -> oneshot::Receiver<Result<Option<PathBuf>>> {
        let (answer, path) = oneshot::channel();
        let documents = documents_dir();
        let free = std::fs::create_dir_all(&documents)
            .map(|()| {
                let mut given = self.saves.borrow_mut();
                let path = free_name(&documents, suggested.unwrap_or("file"), |path| {
                    given.contains(path) || path.exists()
                });
                given.insert(path.clone());
                Some(path)
            })
            .map_err(anyhow::Error::from);
        answer.send(free).ok();
        path
    }

    /// Shows a file in the preview of iOS, or offers the apps that open it.
    pub(super) fn open(&self, over: Option<Retained<UIViewController>>, path: &Path) {
        if path.is_dir() {
            reveal(path);
            return;
        }
        let (Some(over), Some(path)) = (over, path.to_str()) else {
            log::error!("GPUI iOS: there is nothing to show this file in");
            return;
        };
        let mtm = over.mtm();
        let view = over.view();
        let shown = UIDocumentInteractionController::interactionControllerWithURL(
            &NSURL::fileURLWithPath(&NSString::from_str(path)),
            mtm,
        );
        let delegate = PreviewDelegate::new(over, mtm);
        shown.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        if !shown.presentPreviewAnimated(true)
            && let Some(view) = view
            && !shown.presentOptionsMenuFromRect_inView_animated(view.bounds(), &view, true)
        {
            log::warn!("GPUI iOS: nothing on this device opens this file");
        }
        self.preview.replace(Some((shown, delegate)));
    }
}

/// Opens the folder of `path` in the Files app, which shows the Documents
/// folder of this app.
pub(super) fn reveal(path: &Path) {
    let folder = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let Some(url) = folder
        .to_str()
        .and_then(|folder| {
            NSURL::fileURLWithPath_isDirectory(&NSString::from_str(folder), true).absoluteString()
        })
        .and_then(|url| {
            let url = url.to_string().replacen("file://", "shareddocuments://", 1);
            NSURL::URLWithString(&NSString::from_str(&url))
        })
    else {
        log::error!("GPUI iOS: this folder has no address");
        return;
    };
    let mtm = MainThreadMarker::new().expect("UIKit requires the main thread");
    // SAFETY: on the main thread, with no options.
    unsafe {
        UIApplication::sharedApplication(mtm).openURL_options_completionHandler(
            &url,
            &NSDictionary::new(),
            None,
        );
    }
}

fn documents_dir() -> PathBuf {
    Path::new(&NSHomeDirectory().to_string()).join("Documents")
}

/// `name`, or `name (1)` and on when it is taken, as a browser does.
fn free_name(folder: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let name = Path::new(name)
        .file_name()
        .unwrap_or_else(|| "file".as_ref());
    let first = folder.join(name);
    if !taken(&first) {
        return first;
    }
    let stem = first.file_stem().unwrap_or(name).to_string_lossy();
    let extension = first
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    (1..)
        .map(|n| folder.join(format!("{stem} ({n}){extension}")))
        .find(|path| !taken(path))
        .expect("one of the names is free")
}

fn give(answer: Answer, chosen: Result<Option<Vec<PathBuf>>>) {
    if answer.send(chosen).is_err() {
        log::debug!("GPUI iOS: nobody waits for the chosen files any more");
    }
}

/// The photos of one pick, which come in one by one in any order.
struct Arriving {
    photos: Vec<Option<PathBuf>>,
    left: usize,
    answer: Option<Answer>,
}

impl Arriving {
    fn arrived(&mut self, index: usize, photo: Result<PathBuf>) {
        match photo {
            Ok(path) => self.photos[index] = Some(path),
            Err(error) => log::error!("GPUI iOS: a chosen photo could not be read: {error:#}"),
        }
        self.left -= 1;
        if self.left > 0 {
            return;
        }
        let photos: Vec<_> = self.photos.drain(..).flatten().collect();
        if let Some(answer) = self.answer.take() {
            give(
                answer,
                if photos.is_empty() {
                    Err(anyhow!("none of the chosen photos could be read"))
                } else {
                    Ok(Some(photos))
                },
            );
        }
    }
}

fn load_photos(photos: Vec<Retained<NSItemProvider>>, answer: Answer) {
    let arriving = Arc::new(Mutex::new(Arriving {
        photos: vec![None; photos.len()],
        left: photos.len(),
        answer: Some(answer),
    }));
    for (index, photo) in photos.into_iter().enumerate() {
        // The kind everyone can see first: an iPhone photo is offered as HEIC
        // and as JPEG.
        let Some(kind) = [
            "com.compuserve.gif",
            "public.png",
            "public.jpeg",
            "public.image",
            "public.movie",
        ]
        .map(NSString::from_str)
        .into_iter()
        .find(|kind| photo.hasItemConformingToTypeIdentifier(kind)) else {
            arriving
                .lock()
                .arrived(index, Err(anyhow!("it is no picture or video")));
            continue;
        };
        let arriving = arriving.clone();
        let loaded = RcBlock::new(move |url: *mut NSURL, error: *mut NSError| {
            // SAFETY: null or an object that lives as long as this call.
            let (url, error) = unsafe { (url.as_ref(), error.as_ref()) };
            let photo = match (url.and_then(|url| url.path()), error) {
                (Some(path), _) => keep(Path::new(&path.to_string())),
                (None, Some(error)) => Err(anyhow!("{}", error.localizedDescription())),
                (None, None) => Err(anyhow!("it has no file")),
            };
            arriving.lock().arrived(index, photo);
        });
        // SAFETY: the block holds an index and a lock, which may go to the
        // queue it is called on.
        unsafe { photo.loadFileRepresentationForTypeIdentifier_completionHandler(&kind, &loaded) };
    }
}

/// Moves a file that iOS deletes after this call into our temporary folder.
fn keep(file: &Path) -> Result<PathBuf> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let folder = std::env::temp_dir()
        .join(PICKED)
        .join(COUNT.fetch_add(1, Ordering::Relaxed).to_string());
    std::fs::create_dir_all(&folder)?;
    let kept = folder.join(file.file_name().unwrap_or_else(|| "photo".as_ref()));
    if std::fs::rename(file, &kept).is_err() {
        std::fs::copy(file, &kept)?;
    }
    Ok(kept)
}

struct Picking {
    answer: Cell<Option<Answer>>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "GPUIIosPickerDelegate"]
    #[ivars = Picking]
    struct PickerDelegate;

    unsafe impl NSObjectProtocol for PickerDelegate {}

    unsafe impl PhotoPickerDelegate for PickerDelegate {
        #[unsafe(method(picker:didFinishPicking:))]
        fn picked_photos(
            &self,
            picker: &PHPickerViewController,
            results: &NSArray<PHPickerResult>,
        ) {
            picker.dismissViewControllerAnimated_completion(true, None);
            let Some(answer) = self.ivars().answer.take() else {
                return;
            };
            if results.is_empty() {
                give(answer, Ok(None));
                return;
            }
            // SAFETY: a plain getter.
            let photos = results
                .iter()
                .map(|result| unsafe { result.itemProvider() });
            load_photos(photos.collect(), answer);
        }
    }

    unsafe impl UIAdaptivePresentationControllerDelegate for PickerDelegate {
        #[unsafe(method(presentationControllerDidDismiss:))]
        fn swiped_away(&self, _presentation: &UIPresentationController) {
            self.cancelled();
        }
    }

    unsafe impl UIDocumentPickerDelegate for PickerDelegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn picked_files(&self, _picker: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            let Some(answer) = self.ivars().answer.take() else {
                return;
            };
            let files: Vec<_> = (urls.iter())
                .filter_map(|url| url.path().map(|path| PathBuf::from(path.to_string())))
                .collect();
            give(answer, Ok((!files.is_empty()).then_some(files)));
        }

        #[unsafe(method(documentPickerWasCancelled:))]
        fn files_cancelled(&self, _picker: &UIDocumentPickerViewController) {
            self.cancelled();
        }
    }
);

impl PickerDelegate {
    fn new(answer: Answer, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Picking {
            answer: Cell::new(Some(answer)),
        });
        // SAFETY: `init` of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }

    fn cancelled(&self) {
        if let Some(answer) = self.ivars().answer.take() {
            give(answer, Ok(None));
        }
    }
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "GPUIIosPreviewDelegate"]
    #[ivars = Retained<UIViewController>]
    struct PreviewDelegate;

    unsafe impl NSObjectProtocol for PreviewDelegate {}

    unsafe impl UIDocumentInteractionControllerDelegate for PreviewDelegate {
        #[unsafe(method_id(documentInteractionControllerViewControllerForPreview:))]
        fn over(&self, _shown: &UIDocumentInteractionController) -> Retained<UIViewController> {
            self.ivars().clone()
        }
    }
);

impl PreviewDelegate {
    fn new(over: Retained<UIViewController>, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(over);
        // SAFETY: `init` of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }
}

// objc2-photos-ui 0.3.2 has the picker itself for macOS only.
#[link(name = "PhotosUI", kind = "framework")]
unsafe extern "C" {}

extern_class!(
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct PHPickerViewController;
);

impl PHPickerViewController {
    extern_methods!(
        #[unsafe(method(initWithConfiguration:))]
        #[unsafe(method_family = init)]
        unsafe fn init_with_configuration(
            this: Allocated<Self>,
            configuration: &PHPickerConfiguration,
        ) -> Retained<Self>;

        // Held weakly by the picker.
        #[unsafe(method(setDelegate:))]
        #[unsafe(method_family = none)]
        unsafe fn set_delegate(&self, delegate: Option<&ProtocolObject<dyn PhotoPickerDelegate>>);
    );
}

extern_protocol!(
    #[name = "PHPickerViewControllerDelegate"]
    unsafe trait PhotoPickerDelegate: NSObjectProtocol {
        #[unsafe(method(picker:didFinishPicking:))]
        #[unsafe(method_family = none)]
        fn picked_photos(&self, picker: &PHPickerViewController, results: &NSArray<PHPickerResult>);
    }
);
