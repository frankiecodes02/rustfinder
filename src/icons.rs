//! Windows only: the pictures that Explorer shows for files and folders.

use std::{
    cmp::Reverse,
    collections::HashMap,
    ffi::c_void,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        mpsc::{Receiver, channel},
    },
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use windows_sys::{
    Win32::{
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
            GetDIBits, GetObjectW, HBITMAP, HDC, ReleaseDC,
        },
        Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL},
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        UI::{
            Controls::{HIMAGELIST, ILD_TRANSPARENT, ImageList_GetIcon},
            Shell::{
                SHFILEINFOW, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
                SHGetImageList, SHIL_EXTRALARGE, SHIL_LARGE,
            },
            WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO},
        },
    },
    core::GUID,
};

const IID_IIMAGELIST: GUID = GUID::from_u128(0x46EB5926_582E_4017_9FDF_E8998DAA0950);
/// The width of the smaller of the two sizes that are loaded, in pixels.
const SMALL: f32 = 32.0;
/// Pictures to keep between searches. Many files share one.
const KEEP: usize = 256;

/// The number of a picture in the list that Windows keeps, and which size.
type Id = (i32, bool);

/// Windows can take a second to read a huge program that it has not seen
/// before. With a few threads, that does not hold up the other pictures.
const THREADS: usize = 3;
/// Windows may at first give the picture of the kind of file, and find that of
/// the file itself only later. When to ask again, in milliseconds.
const AGAIN: [u64; 2] = [300, 1500];

struct Request {
    path: PathBuf,
    folder: bool,
    large: bool,
    /// Only look at the kind of file, which is quick. Shown until the real
    /// picture is there.
    kind_only: bool,
    /// The newest frame is served first, and in it the topmost row.
    order: (bool, u64, Reverse<usize>),
    /// Not to be served before this.
    not_before: Instant,
    /// How often it was asked before.
    tries: usize,
}

struct Loaded {
    path: PathBuf,
    kind_only: bool,
    icon: Option<(Id, ColorImage)>,
}

#[derive(Default)]
struct Queue {
    waiting: Mutex<Vec<Request>>,
    added: Condvar,
}

impl Queue {
    fn add(&self, request: Request) {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).push(request);
        self.added.notify_one();
    }

    fn clear(&self) {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// The most urgent request. Waits until there is one.
    fn take(&self) -> Request {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let now = Instant::now();
            let ready = waiting.iter().enumerate().filter(|(_, request)| request.not_before <= now);
            if let Some((at, _)) = ready.max_by_key(|(_, request)| request.order) {
                return waiting.swap_remove(at);
            }
            waiting = match waiting.iter().map(|request| request.not_before).min() {
                Some(next) => {
                    let (waiting, _) =
                        self.added.wait_timeout(waiting, next - now).unwrap_or_else(PoisonError::into_inner);
                    waiting
                }
                None => self.added.wait(waiting).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }
}

pub struct Icons {
    queue: Arc<Queue>,
    loaded: Receiver<Loaded>,
    /// `None` while loading, and if there is no picture.
    of_path: HashMap<PathBuf, Option<Id>>,
    textures: HashMap<Id, TextureHandle>,
    requests: usize,
}

impl Icons {
    pub fn start(ctx: &Context) -> Self {
        let queue = Arc::<Queue>::default();
        let (outbox, loaded) = channel();
        for _ in 0..THREADS {
            let (queue, outbox, ctx) = (queue.clone(), outbox.clone(), ctx.clone());
            thread::spawn(move || {
                let loader = Loader::new();
                loop {
                    let request = queue.take();
                    let icon = loader.load(&request);
                    let Request { path, kind_only, tries, .. } = &request;
                    let (path, kind_only) = (path.clone(), *kind_only);
                    if let (Some(wait), Some((id, _))) = (AGAIN.get(*tries), &icon)
                        && !kind_only
                        && has_its_own(&path)
                        && number_of(&path, request.folder, true) == Some(id.0)
                    {
                        let not_before = Instant::now() + Duration::from_millis(*wait);
                        queue.add(Request { not_before, tries: tries + 1, ..request });
                    }
                    if outbox.send(Loaded { path, kind_only, icon }).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Self { queue, loaded, of_path: HashMap::new(), textures: HashMap::new(), requests: 0 }
    }

    /// Take in what has been loaded since the last frame.
    pub fn receive(&mut self, ctx: &Context) {
        while let Ok(Loaded { path, kind_only, icon }) = self.loaded.try_recv() {
            let Some((id, image)) = icon else { continue };
            self.textures
                .entry(id)
                .or_insert_with(|| ctx.load_texture("icon", image, TextureOptions::LINEAR));
            let known = self.of_path.entry(path).or_default();
            if known.is_none() || !kind_only {
                *known = Some(id);
            }
        }
    }

    /// The picture of a file, if it is loaded. If not, it is on its way.
    /// `width` is in pixels.
    pub fn get(&mut self, ctx: &Context, path: PathBuf, folder: bool, width: f32) -> Option<&TextureHandle> {
        let Some(id) = self.of_path.get(&path) else {
            self.requests += 1;
            for kind_only in [true, false] {
                let order = (kind_only, ctx.cumulative_frame_nr(), Reverse(self.requests));
                let large = width > SMALL;
                let not_before = Instant::now();
                self.queue.add(Request { path: path.clone(), folder, large, kind_only, order, not_before, tries: 0 });
            }
            self.of_path.insert(path, None);
            return None;
        };
        self.textures.get(id.as_ref()?)
    }

    /// Forget which file has which picture: it may have changed by the next
    /// search. Also needed when icons are to have another size.
    pub fn forget(&mut self) {
        self.of_path.clear();
        self.queue.clear();
        if self.textures.len() > KEEP {
            self.textures.clear();
        }
    }
}

/// Files of this kind usually do not look alike.
fn has_its_own(path: &Path) -> bool {
    let kind = path.extension().unwrap_or_default();
    ["exe", "lnk", "url"].iter().any(|own| kind.eq_ignore_ascii_case(own))
}

/// What a thread needs to load pictures.
struct Loader {
    lists: [Option<HIMAGELIST>; 2],
}

impl Loader {
    /// Call this once, first thing on a thread of its own.
    fn new() -> Self {
        // Windows fails if threads ask for their first list at the same time.
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: nothing on this thread has used COM before.
        unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
        Self { lists: [SHIL_LARGE, SHIL_EXTRALARGE].map(image_list) }
    }

    fn load(&self, request: &Request) -> Option<(Id, ColorImage)> {
        let list = self.lists[usize::from(request.large)]?;
        let number = number_of(&request.path, request.folder, request.kind_only)?;
        Some(((number, request.large), picture(list, number)?))
    }
}

/// One of the lists of pictures that Windows keeps. Never released, as it is
/// needed until exit.
fn image_list(size: u32) -> Option<HIMAGELIST> {
    let mut list: *mut c_void = null_mut();
    // SAFETY: the GUID is that of the interface asked for, which can be used as
    // a HIMAGELIST. The result is checked.
    let result = unsafe { SHGetImageList(size as i32, &IID_IIMAGELIST, &mut list) };
    (result == 0 && !list.is_null()).then_some(list as HIMAGELIST)
}

fn number_of(path: &Path, folder: bool, kind_only: bool) -> Option<i32> {
    let ask = |path: &std::ffi::OsStr, attributes, flags| {
        let wide: Vec<u16> = path.encode_wide().chain([0]).collect();
        // SAFETY: `wide` is NUL-terminated, and the struct is plain data whose
        // size is passed along.
        unsafe {
            let mut info: SHFILEINFOW = std::mem::zeroed();
            let size = size_of::<SHFILEINFOW>() as u32;
            (SHGetFileInfoW(wide.as_ptr(), attributes, &mut info, size, flags) != 0).then_some(info.iIcon)
        }
    };
    let of_kind = || {
        let attributes = if folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
        ask(path.file_name()?, attributes, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES)
    };
    if kind_only {
        return of_kind();
    }
    // The path can be too long, or access denied. The kind of file is still known.
    ask(path.as_os_str(), 0, SHGFI_SYSICONINDEX).or_else(of_kind)
}

fn picture(list: HIMAGELIST, number: i32) -> Option<ColorImage> {
    // SAFETY: every handle is checked, used only while it is valid, and freed once.
    unsafe {
        let icon: HICON = ImageList_GetIcon(list, number, ILD_TRANSPARENT);
        if icon.is_null() {
            return None;
        }
        let mut info: ICONINFO = std::mem::zeroed();
        let known = GetIconInfo(icon, &mut info) != 0;
        DestroyIcon(icon);
        if !known {
            return None;
        }
        let screen = GetDC(null_mut());
        let image = draw(screen, &info);
        ReleaseDC(null_mut(), screen);
        for bitmap in [info.hbmColor, info.hbmMask] {
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
        }
        image
    }
}

/// # Safety
/// The bitmaps in `info` must be valid or null.
unsafe fn draw(screen: HDC, info: &ICONINFO) -> Option<ColorImage> {
    let (mut pixels, size) = unsafe { read(screen, info.hbmColor)? };
    if pixels.iter().all(|&[.., alpha]| alpha == 0) {
        // An old icon: what is see-through is in a picture of its own, in white.
        let (mask, mask_size) = unsafe { read(screen, info.hbmMask)? };
        if mask_size != size {
            return None;
        }
        for (pixel, mask) in pixels.iter_mut().zip(mask) {
            pixel[3] = if mask[0] == 0 { 255 } else { 0 };
        }
    }
    let rgba: Vec<u8> = pixels.into_iter().flat_map(|[b, g, r, a]| [r, g, b, a]).collect();
    Some(ColorImage::from_rgba_unmultiplied(size, &rgba))
}

/// The pixels as blue, green, red and alpha, from the top left.
///
/// # Safety
/// `bitmap` must be valid or null.
unsafe fn read(screen: HDC, bitmap: HBITMAP) -> Option<(Vec<[u8; 4]>, [usize; 2])> {
    // SAFETY: the structs are plain data of the right size, and the buffer has
    // room for all rows that are asked for.
    unsafe {
        let mut about: BITMAP = std::mem::zeroed();
        if bitmap.is_null()
            || GetObjectW(bitmap, size_of::<BITMAP>() as i32, (&raw mut about).cast()) == 0
            || !(1..=256).contains(&about.bmWidth)
            || !(1..=256).contains(&about.bmHeight)
        {
            return None;
        }
        let mut format: BITMAPINFO = std::mem::zeroed();
        format.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: about.bmWidth,
            // Negative: from the top down.
            biHeight: -about.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let size = [about.bmWidth as usize, about.bmHeight as usize];
        let mut pixels = vec![[0; 4]; size[0] * size[1]];
        let rows = about.bmHeight as u32;
        let buffer = pixels.as_mut_ptr().cast();
        (GetDIBits(screen, bitmap, 0, rows, buffer, &mut format, DIB_RGB_COLORS) != 0).then_some((pixels, size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(paths: &[(&str, bool)], large: bool, kind_only: bool) -> Vec<(Id, ColorImage)> {
        let paths: Vec<(PathBuf, bool)> = paths.iter().map(|&(path, folder)| (path.into(), folder)).collect();
        thread::spawn(move || {
            let loader = Loader::new();
            let order = (false, 0, Reverse(0));
            let not_before = Instant::now();
            let load = |(path, folder)| {
                loader.load(&Request { path, folder, large, kind_only, order, not_before, tries: 0 }).unwrap()
            };
            paths.into_iter().map(load).collect()
        })
        .join()
        .unwrap()
    }

    #[test]
    fn the_newest_and_topmost_is_loaded_first() {
        let queue = Queue::default();
        for (name, kind_only, frame, number) in
            [("old", false, 1, 1), ("low", false, 2, 3), ("top", false, 2, 2), ("kind", true, 1, 4)]
        {
            let order = (kind_only, frame, Reverse(number));
            let not_before = Instant::now();
            let path = name.into();
            queue.add(Request { path, folder: false, large: false, kind_only, order, not_before, tries: 0 });
        }
        let again = Request { path: "again".into(), not_before: Instant::now() + Duration::from_millis(50), ..queue.take() };
        let not_before = again.not_before;
        queue.add(again);
        for name in ["top", "low", "old", "again"] {
            assert_eq!(queue.take().path, Path::new(name));
        }
        assert!(Instant::now() >= not_before);
    }

    #[test]
    fn the_kind_of_a_file_is_known_without_the_file() {
        let icons = load(&[(r"C:\no\a.exe", false), (r"C:\no\a.txt", false), (r"C:\no\a", true)], false, true);
        assert!(icons[0].0 != icons[1].0 && icons[1].0 != icons[2].0 && icons[0].0 != icons[2].0);
    }

    #[test]
    fn programs_folders_and_files_have_their_own_pictures() {
        let windows = std::env::var("SystemRoot").unwrap();
        let program = format!(r"{windows}\explorer.exe");
        let other = format!(r"{windows}\regedit.exe");
        let missing = format!(r"{windows}\no such folder\{}\a.txt", "x".repeat(300));
        for (large, width) in [(false, 32), (true, 48)] {
            let paths = [(&*program, false), (&other, false), (&windows, true), (&missing, false)];
            let icons = load(&paths, large, false);
            for (i, (id, image)) in icons.iter().enumerate() {
                assert_eq!(image.resolution(), [width; 2]);
                assert!(image.pixels().iter().any(|p| p.a() == 255), "picture {i} is see-through");
                assert!(image.pixels().iter().any(|p| p.a() < 255), "picture {i} is a full square");
                assert!(icons[..i].iter().all(|(other, _)| other != id), "picture {i} is not its own");
            }
        }
    }
}
