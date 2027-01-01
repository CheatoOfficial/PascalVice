//! The window: the questions, a line that explains them, and Play, in
//! PascalVice's violet and orchid sunset colours.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    COLORREF, CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, CLEARTYPE_QUALITY,
    CreateCompatibleDC, CreateDIBSection, CreateFontIndirectW, CreateSolidBrush, DIB_RGB_COLORS,
    DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_TOP,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GdiFlush,
    GetMonitorInfoW, HBRUSH, HDC, HFONT, InvalidateRect, LOGFONTW, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow, PAINTSTRUCT, PtInRect,
    ScreenToClient, SelectObject, SetBkColor, SetBkMode, SetDIBitsToDevice, SetTextColor,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::{
    COMBOBOXINFO, DRAWITEMSTRUCT, GetComboBoxInfo, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
    InitCommonControlsEx, MEASUREITEMSTRUCT, ODS_COMBOBOXEDIT, ODS_DISABLED, ODS_FOCUS,
    ODS_NOFOCUSRECT, ODS_SELECTED, ODT_BUTTON, ODT_COMBOBOX, SetWindowTheme, WM_MOUSELEAVE,
};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, IsWindowEnabled, SetFocus, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_RETURN,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{PCWSTR, w};

use crate::art;
use crate::choices::{
    Choices, CpuTier, GUARDED, HANG_GUARD, Preset, QUESTIONS, Size, cpu_tier, extras, shape, sizes,
};
use crate::engine::{self, Folders};
use crate::start::{End, News, Start, obstacle};
use crate::system::{self, Together, say, wide};
use crate::update::{self, Offer};

const CLASS: PCWSTR = w!("PascalVice");
const NAME: &str = "PascalVice";
const BY: &str = "by chea.to / Ausbloke";
const PAGE: &str = "https://chea.to";
/// Asked after the card stopped, where the hang workaround is not on.
const GUARD: &str = "Turn on \"Hang workaround\" for the next start?\n\nIt has kept this crash away for two players so far, \
but it is not a proven fix. It costs about 16% of the frame rate. You can turn it off again in this window.";
const NEWS: u32 = WM_APP + 1;
const END: u32 = WM_APP + 2;
/// The search for the game's folder has ended.
const FOUND: u32 = WM_APP + 3;
const UPDATE_CHECKED: u32 = WM_APP + 4;
const UPDATE_INSTALLED: u32 = WM_APP + 5;
const SS_NOPREFIX: u32 = 0x80;
const SS_CENTERIMAGE: u32 = 0x200;
const DM_GETDEFID: u32 = WM_USER;
const DC_HASDEFID: isize = 0x534B;
/// The timer that moves the bar while it only says that something is going on.
const TICK: usize = 1;

// Places and sizes for a screen at 100 %.
const WIDTH: i32 = 468;
const HEIGHT: i32 = 868;
const HEAD: i32 = 128;
const EDGE: i32 = 24;
const ANSWER: i32 = 158;
const ROW: i32 = 34;
const LINE: i32 = 26;
const BUTTON: i32 = 44;
/// How far the light around Play reaches.
const SPREAD: i32 = 14;

/// What Enter and Esc stand for.
const PLAY: usize = IDOK as usize;
const LEAVE: usize = IDCANCEL as usize;
const BROWSE: usize = 100;
const FOLDER: usize = 101;
const UPDATE: usize = 102;
const PRESET: usize = 103;
/// The resolutions; the lists of [`QUESTIONS`] follow.
const LISTS: usize = 200;

const FOLDER_HINT: &str =
    "The folder of your own copy of the game, the one with game_scarlett_master.exe in it.";
const SIZE_HINT: &str =
    "It may be larger than your screen: scaled down, the picture looks calmer. Larger is slower.";
const PRESET_HINT: &str =
    "A starting point for the rows below. Potato aims for 60 shown frames a second on the smallest cards: 30 real frames with 2x frame generation. Auto picks one for this PC. Changing any row yourself sets this to Custom.";

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ready,
    /// Between Play and the title's window.
    Busy,
    /// The title runs, and this window is hidden.
    Playing,
}

struct Window {
    handle: HWND,
    labels: [HWND; 3 + QUESTIONS.len()],
    folder: HWND,
    browse: HWND,
    preset: HWND,
    lists: [HWND; 1 + QUESTIONS.len()],
    hint: HWND,
    play: HWND,
    update: HWND,
    update_checking: Cell<bool>,
    update_installing: Cell<bool>,
    update_offer: RefCell<Option<Offer>>,
    relaunch: RefCell<Option<PathBuf>>,
    at: Arc<Folders>,
    card: String,
    sizes: Vec<Size>,
    choices: RefCell<Choices>,
    state: Cell<State>,
    /// When Play turned into Stop or back.
    turned: Cell<Option<Instant>>,
    /// Close as soon as the thread behind Play has ended.
    leave: Cell<bool>,
    stop: Arc<AtomicBool>,
    preparing: RefCell<Arc<Together>>,
    dpi: Cell<i32>,
    /// For text, for the window's name, for the line below it and for Play.
    fonts: Cell<[HFONT; 4]>,
    focus: Cell<HWND>,
    /// The window, a field, a field that cannot be changed, a chosen line.
    brushes: [HBRUSH; 4],
    /// The control under the mouse.
    hot: Cell<HWND>,
    /// The head of the window as drawn last, for its width and height.
    head: RefCell<Option<(i32, i32, Vec<u32>)>>,
    /// Where `BY` is, to be clicked.
    link: Cell<RECT>,
    /// How much of the work behind Play is done, when that is known.
    share: Cell<Option<(u64, u64)>>,
    /// Steps of the bar that runs across while it is not.
    phase: Cell<u32>,
    /// What this PC is, shown when there is nothing else to explain.
    pc: String,
    /// The PC, kept for the presets.
    screen: Size,
    memory: Option<f64>,
    cpu: CpuTier,
    cores: usize,
    /// The game's folder is being looked for.
    looking: Cell<bool>,
}

/// Opens the window and stays until it is closed.
pub fn open() {
    // Keep the legacy mutex name to prevent simultaneous game launches
    // even if an older launcher is installed beside PascalVice.
    let (mutex, second) = unsafe {
        let handle = CreateMutexW(null(), 0, w!(r"Local\BudgetVice"));
        (handle, GetLastError() == ERROR_ALREADY_EXISTS)
    };
    if mutex.is_null() {
        say(null_mut(), "Could not reserve the launcher instance.", MB_ICONERROR);
        return;
    }
    if second {
        unsafe { CloseHandle(mutex) };
        return show_the_first();
    }
    let root = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_owned))
        .unwrap_or_default();
    let window = Window::new(Folders { root });
    window.show();
    let mut message = MSG::default();
    // SAFETY: the usual loop; `window` lives until it has ended.
    unsafe {
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            // Enter held down is one Enter, not Play and Stop by turns.
            let held = message.lParam & (1 << 30) != 0;
            if message.message == WM_KEYDOWN && message.wParam == VK_RETURN as usize && held {
                continue;
            }
            if IsDialogMessageW(window.handle, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    let relaunch = window.relaunch.take();
    unsafe { CloseHandle(mutex) };
    if let Some(target) = relaunch {
        if let Err(error) = std::process::Command::new(&target)
            .current_dir(target.parent().expect("installed launcher has a folder"))
            .spawn()
        {
            say(
                null_mut(),
                &format!("The update is installed, but could not open automatically:\n{}\n\n{error}", target.display()),
                MB_ICONWARNING,
            );
        }
    }
}

fn show_the_first() {
    // SAFETY: plain calls on a window that may be gone by then.
    unsafe {
        let mut first = FindWindowW(CLASS, null());
        if first.is_null() {
            first = FindWindowW(w!("PascalVODKA"), null());
        }
        if !first.is_null() && IsWindowVisible(first) != 0 {
            ShowWindow(first, SW_RESTORE);
            SetForegroundWindow(first);
        } else {
            say(null_mut(), "The game is still running.", MB_ICONINFORMATION);
        }
    }
}

impl Window {
    fn new(at: Folders) -> Box<Self> {
        // SAFETY: the class and the controls are made with texts that end
        // with a zero, and every handle is used by this thread alone.
        unsafe {
            let all = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_STANDARD_CLASSES,
            };
            InitCommonControlsEx(&all);
            let brushes = [art::INK, art::PANEL, art::PANEL_OFF, art::ROYAL]
                .map(|c| CreateSolidBrush(swap(c)));
            let module = GetModuleHandleW(null());
            let icon = |size| LoadImageW(module, 1 as PCWSTR, IMAGE_ICON, size, size, LR_SHARED);
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(procedure),
                hInstance: module,
                hIcon: icon(GetSystemMetrics(SM_CXICON)),
                hIconSm: icon(GetSystemMetrics(SM_CXSMICON)),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: brushes[0],
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassExW(&class);
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            let handle = CreateWindowExW(
                0,
                CLASS,
                wide(NAME).as_ptr(),
                style,
                CW_USEDEFAULT,
                0,
                100,
                100,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            dark_frame(handle);
            let control = |class: PCWSTR, text: &str, style: u32, id: usize| {
                let style = WS_CHILD | WS_VISIBLE | style;
                CreateWindowExW(
                    0,
                    class,
                    wide(text).as_ptr(),
                    style,
                    0,
                    0,
                    10,
                    10,
                    handle,
                    id as HMENU,
                    module,
                    null(),
                )
            };
            let label = |text: &str| control(w!("STATIC"), text, SS_CENTERIMAGE, 0);
            let combo = |control_id: usize| {
                let style = (CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32
                    | WS_VSCROLL
                    | WS_TABSTOP;
                let list = control(w!("COMBOBOX"), "", style, control_id);
                SetWindowSubclass(list, Some(control_procedure), 1, 0);
                // The list that opens: dark, its scroll bar too.
                let mut info = COMBOBOXINFO {
                    cbSize: size_of::<COMBOBOXINFO>() as u32,
                    ..Default::default()
                };
                if GetComboBoxInfo(list, &mut info) != 0 {
                    SetWindowTheme(info.hwndList, w!("DarkMode_Explorer"), null());
                }
                list
            };

            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(
                MonitorFromWindow(handle, MONITOR_DEFAULTTOPRIMARY),
                &mut monitor,
            );
            let place = monitor.rcMonitor;
            let screen = (
                (place.right - place.left).max(0) as u32,
                (place.bottom - place.top).max(0) as u32,
            );
            let (card, memory) =
                system::card().map_or((String::new(), None), |(name, gib)| (name, Some(gib)));
            let refresh = system::refresh();
            let cpu = cpu_tier();
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
            let suggested = Choices::suggested_for(memory, screen, cpu, cores);
            let best = suggested.size;
            let saved = at.answered();
            let had_preset = saved.lines().any(|line| line.trim_start().starts_with("preset"));
            let old_file = !saved.trim().is_empty() && !had_preset;
            let mut choices = suggested.with(&saved);
            choices.refresh = refresh;
            choices.intel = card.to_ascii_lowercase().contains("intel");
            choices = at.followed(choices);
            if old_file {
                // A file from before presets existed: keep the answers the player had.
                choices.preset = Preset::Custom;
            } else if choices.preset != Preset::Custom {
                let preset = choices.preset;
                choices.apply_preset(preset, memory, screen, cpu, cores);
            }
            let pc = [
                Some(if card.is_empty() { "Graphics card not found".to_owned() } else { card.clone() }),
                memory.map(|gib| format!("{gib:.0} GB")),
                Some(format!("{} x {} at {refresh} Hz", screen.0, screen.1)),
                system::cpu(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("  ·  ");
            let pc = format!("This PC: {pc}");
            let mut offered = sizes();
            if !offered.contains(&choices.size) {
                offered.push(choices.size);
            }

            // Made in the order Tab goes through them, each after its label.
            let mut labels = [null_mut(); 3 + QUESTIONS.len()];
            let mut lists = [null_mut(); 1 + QUESTIONS.len()];
            labels[0] = label("Game folder");
            let folder = control(
                w!("EDIT"),
                &choices.game.to_string_lossy(),
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                FOLDER,
            );
            let browse = control(
                w!("BUTTON"),
                "Browse…",
                BS_OWNERDRAW as u32 | WS_TABSTOP,
                BROWSE,
            );
            SetWindowSubclass(browse, Some(control_procedure), 1, 0);
            labels[1] = label("Preset");
            let preset = combo(PRESET);
            for choice in Preset::OFFERED {
                add(preset, choice.label());
            }
            choose(preset, choices.preset.index());
            labels[2] = label("Resolution");
            lists[0] = combo(LISTS);
            for &(w, h) in &offered {
                let note = if (w, h) == best { "  (recommended)" } else { "" };
                add(lists[0], &format!("{w} x {h}   {}{note}", shape((w, h))));
            }
            choose(
                lists[0],
                offered.iter().position(|&s| s == choices.size).unwrap_or(0),
            );
            for (i, question) in QUESTIONS.iter().enumerate() {
                labels[3 + i] = label(question.label);
                lists[1 + i] = combo(LISTS + 1 + i);
                for answer in question.answers {
                    add(lists[1 + i], answer.text);
                }
                choose(lists[1 + i], choices.answers[i]);
            }
            let play = control(
                w!("BUTTON"),
                "Play",
                BS_OWNERDRAW as u32 | WS_TABSTOP,
                PLAY,
            );
            SetWindowSubclass(play, Some(control_procedure), 1, 0);
            let update = control(
                w!("BUTTON"),
                "Check for updates",
                BS_OWNERDRAW as u32 | WS_TABSTOP,
                UPDATE,
            );
            SetWindowSubclass(update, Some(control_procedure), 1, 0);
            let hint = control(w!("STATIC"), "", SS_NOPREFIX, 0);

            let window = Box::new(Self {
                handle,
                labels,
                folder,
                browse,
                preset,
                lists,
                hint,
                play,
                update,
                update_checking: Cell::new(false),
                update_installing: Cell::new(false),
                update_offer: RefCell::new(None),
                relaunch: RefCell::new(None),
                at: Arc::new(at),
                card,
                sizes: offered,
                choices: RefCell::new(choices),
                state: Cell::new(State::Ready),
                turned: Cell::new(None),
                leave: Cell::new(false),
                stop: Arc::default(),
                preparing: RefCell::new(Arc::new(Together::new())),
                dpi: Cell::new(96),
                fonts: Cell::new([null_mut(); 4]),
                focus: Cell::new(null_mut()),
                brushes,
                hot: Cell::new(null_mut()),
                head: RefCell::new(None),
                link: Cell::new(RECT::default()),
                share: Cell::new(None),
                phase: Cell::new(0),
                pc,
                screen,
                memory,
                cpu,
                cores,
                looking: Cell::new(false),
            });
            SetWindowLongPtrW(handle, GWLP_USERDATA, &raw const *window as isize);
            window
        }
    }

    /// Shows the window in the middle of the screen.
    fn show(&self) {
        // SAFETY: calls on our own windows from their thread.
        unsafe {
            self.fit(GetDpiForWindow(self.handle), None);
            ShowWindow(self.handle, SW_SHOWNORMAL);
            let game = self.choices.borrow().game.clone();
            let known = !game.as_os_str().is_empty() && game.join(engine::GAME).is_file();
            SetFocus(if known { self.play } else { self.browse });
            if known {
                self.explain("");
            } else {
                // Looked for on this PC's drives, away from the window's thread.
                self.looking.set(true);
                self.explain("Looking for your copy of the game on this PC…");
                let window = self.handle as isize;
                std::thread::spawn(move || {
                    let found = system::find_game(engine::GAME, 60_000);
                    send(window as HWND, FOUND, found);
                });
            }
        }
        if !self.at.root.join(update::DISABLE_STARTUP_CHECK).exists() {
            self.check_update(false);
        }
    }

    /// The search for the game's folder has ended.
    fn found(&self, folder: Option<std::path::PathBuf>) {
        self.looking.set(false);
        if self.state.get() != State::Ready || self.update_installing.get() {
            return;
        }
        let mut text = [0u16; 2048];
        // SAFETY: the buffer is as large as said.
        let length = unsafe { GetWindowTextW(self.folder, text.as_mut_ptr(), text.len() as i32) };
        let typed = String::from_utf16_lossy(&text[..length.max(0) as usize]);
        let typed_ok = Path::new(typed.trim()).join(engine::GAME).is_file();
        match folder {
            Some(found) if !typed_ok => {
                let shown = found.display().to_string();
                // SAFETY: the text ends with a zero and outlives the call.
                unsafe {
                    SetWindowTextW(self.folder, wide(&shown).as_ptr());
                    if GetFocus() == self.browse {
                        SetFocus(self.play);
                    }
                }
                self.explain(&format!("Found your game: {shown}"));
            }
            Some(_) => self.explain(""),
            None if !typed_ok => self.explain(
                "Your game was not found on this PC's drives. Browse to the folder with game_scarlett_master.exe in it.",
            ),
            None => self.explain(""),
        }
    }

    /// Takes the size that belongs to the screen's scale, or the largest one
    /// its height has room for, with this corner or in the middle.
    fn fit(&self, dpi: u32, corner: Option<(i32, i32)>) {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: calls on our own windows from their thread; the results
        // outlive the calls.
        unsafe {
            let near = if corner.is_some() {
                MONITOR_DEFAULTTONEAREST
            } else {
                MONITOR_DEFAULTTOPRIMARY
            };
            GetMonitorInfoW(MonitorFromWindow(self.handle, near), &mut monitor);
            let room = monitor.rcWork;
            let largest = (room.bottom - room.top) * 96 / (HEIGHT + 48);
            self.dpi.set((dpi as i32).min(largest).max(72));
            let mut frame = RECT {
                left: 0,
                top: 0,
                right: self.px(WIDTH),
                bottom: self.px(HEIGHT),
            };
            let style = GetWindowLongPtrW(self.handle, GWL_STYLE) as u32;
            AdjustWindowRectExForDpi(&mut frame, style, 0, 0, dpi);
            let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
            let middle = (
                (room.left + room.right - w) / 2,
                (room.top + room.bottom - h) / 2,
            );
            let (x, y) = corner.unwrap_or(middle);
            SetWindowPos(
                self.handle,
                null_mut(),
                x,
                y.max(room.top),
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.arrange();
    }

    /// A length at 100 % in the pixels of this screen.
    fn px(&self, length: i32) -> i32 {
        (length * self.dpi.get() + 48) / 96
    }

    /// The width of a field's edge and the roundness of its corners.
    fn line(&self) -> (f32, f32) {
        ((self.dpi.get() as f32 / 96.0).max(1.0), self.px(7) as f32)
    }

    /// The top of the `i`th row of questions, at 100 %.
    const fn row(i: usize) -> i32 {
        HEAD + 18 + ROW * i as i32
    }

    /// A place given at 100 %, in the pixels of this screen.
    fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }

    fn folder_field(&self) -> RECT {
        self.rect(ANSWER, Self::row(0), WIDTH - EDGE - ANSWER - 88, LINE)
    }

    fn play_place(&self) -> RECT {
        self.rect(EDGE, HEIGHT - 20 - BUTTON, WIDTH - 2 * EDGE - 159, BUTTON)
    }

    fn glow_place(&self) -> RECT {
        let play = self.play_place();
        let s = self.px(SPREAD);
        RECT {
            left: play.left - s,
            top: play.top - s,
            right: play.right + s,
            bottom: play.bottom + s,
        }
    }

    fn bar_place(&self) -> RECT {
        let below = Self::row(self.labels.len());
        self.rect(EDGE, below + 64, WIDTH - 2 * EDGE, 5)
    }

    /// Puts everything in its place, for the scale the screen has now.
    fn arrange(&self) {
        let font = |size: i32, weight: u32, face: &str, italic: bool, quality: u8| {
            let mut font = LOGFONTW {
                lfHeight: -self.px(size),
                lfWeight: weight as i32,
                lfItalic: u8::from(italic),
                lfQuality: quality,
                ..Default::default()
            };
            for (to, from) in font.lfFaceName.iter_mut().zip(face.encode_utf16()) {
                *to = from;
            }
            // SAFETY: `font` is filled in and outlives the call.
            unsafe { CreateFontIndirectW(&font) }
        };
        let text = font(14, 400, "Segoe UI", false, CLEARTYPE_QUALITY);
        let new = [
            text,
            font(40, 900, "Arial Black", true, ANTIALIASED_QUALITY),
            font(13, 600, "Segoe UI Semibold", false, CLEARTYPE_QUALITY),
            font(16, 800, "Segoe UI", false, CLEARTYPE_QUALITY),
        ];
        let old = self.fonts.replace(new);
        *self.head.borrow_mut() = None;
        // SAFETY: calls on our own windows from their thread; the old fonts
        // are let go of when no control has them any more.
        unsafe {
            let put = |control: HWND, x: i32, y: i32, w: i32, h: i32| {
                SendMessageW(control, WM_SETFONT, text as WPARAM, 0);
                let (x, y, w, h) = (self.px(x), self.px(y), self.px(w), self.px(h));
                SetWindowPos(
                    control,
                    null_mut(),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            };
            let answer = WIDTH - EDGE - ANSWER;
            for (i, &label) in self.labels.iter().enumerate() {
                put(label, EDGE, Self::row(i), ANSWER - EDGE - 8, LINE);
            }
            // The text inside its field, which the window draws.
            put(self.folder, ANSWER + 9, Self::row(0) + 4, answer - 88 - 18, LINE - 8);
            put(self.browse, WIDTH - EDGE - 80, Self::row(0), 80, LINE);
            put(self.preset, ANSWER, Self::row(1), answer, 320);
            put(self.lists[0], ANSWER, Self::row(2), answer, 320);
            for (i, &list) in self.lists[1..].iter().enumerate() {
                put(list, ANSWER, Self::row(3 + i), answer, 320);
            }
            // The height is that of the opened list.
            for &list in [self.preset, self.lists[0]].iter().chain(self.lists[1..].iter()) {
                SendMessageW(list, CB_SETITEMHEIGHT, usize::MAX, self.px(LINE - 6) as isize);
                SendMessageW(list, CB_SETITEMHEIGHT, 0, self.px(LINE - 2) as isize);
            }
            let below = Self::row(self.labels.len());
            put(self.hint, EDGE, below + 2, WIDTH - 2 * EDGE, 58);
            put(self.play, EDGE, HEIGHT - 20 - BUTTON, WIDTH - 2 * EDGE - 159, BUTTON);
            put(self.update, WIDTH - EDGE - 148, HEIGHT - 20 - BUTTON, 148, BUTTON);
            for (i, font) in old.into_iter().enumerate() {
                if !font.is_null() && old[..i].iter().all(|&f| f != font) {
                    DeleteObject(font);
                }
            }
            InvalidateRect(self.handle, null(), 1);
        }
    }

    /// The line below the questions; with nothing to explain, what this PC is.
    fn explain(&self, text: &str) {
        let text = if text.is_empty() { self.pc.as_str() } else { text };
        // SAFETY: the text ends with a zero and outlives the call.
        unsafe { SetWindowTextW(self.hint, wide(text).as_ptr()) };
    }

    /// What the window shows now, as choices, with the switches that
    /// `vice.ini` has now: it may have been edited in the meantime.
    fn read(&self) -> Choices {
        let mut text = [0u16; 2048];
        // SAFETY: the buffer is as large as said.
        let length = unsafe { GetWindowTextW(self.folder, text.as_mut_ptr(), text.len() as i32) };
        // SAFETY: a list answers with the number of the line chosen.
        let chosen = |list| unsafe { SendMessageW(list, CB_GETCURSEL, 0, 0) }.max(0) as usize;
        let mut choices = self.choices.borrow().clone();
        choices.extras = extras(&self.at.answered());
        choices.game =
            engine::game_folder(&String::from_utf16_lossy(&text[..length.max(0) as usize]));
        choices.size = self.sizes[chosen(self.lists[0]).min(self.sizes.len() - 1)];
        choices.preset = Preset::from_index(chosen(self.preset));
        for (i, question) in QUESTIONS.iter().enumerate() {
            choices.answers[i] = chosen(self.lists[1 + i]).min(question.answers.len() - 1);
        }
        choices
    }

    /// Remembers what the window shows.
    fn save(&self) -> std::io::Result<()> {
        let choices = self.read();
        *self.choices.borrow_mut() = choices.clone();
        std::fs::write(self.at.answers(), choices.text())
    }

    fn command(&self, id: usize, what: u32) {
        if self.update_installing.get() {
            return;
        }
        match (id, what) {
            (UPDATE, BN_CLICKED) if self.state.get() == State::Ready => self.choose_update(),
            (BROWSE, BN_CLICKED) => {
                self.browse();
            }
            (FOLDER, EN_SETFOCUS) => {
                self.explain(FOLDER_HINT);
                self.redraw(self.folder_field());
            }
            (FOLDER, EN_KILLFOCUS) => self.redraw(self.folder_field()),
            (PRESET, CBN_SETFOCUS | CBN_DROPDOWN) => self.explain(PRESET_HINT),
            (PRESET, CBN_SELCHANGE) => self.preset_chosen(),
            (LISTS, CBN_SETFOCUS | CBN_DROPDOWN) => self.explain(SIZE_HINT),
            (id, CBN_SETFOCUS | CBN_DROPDOWN) if id > LISTS && id <= LISTS + QUESTIONS.len() => {
                self.explain(QUESTIONS[id - LISTS - 1].hint);
            }
            (id, CBN_SELCHANGE)
                if id == LISTS || (id > LISTS && id <= LISTS + QUESTIONS.len()) =>
            {
                self.setting_changed();
            }
            (PLAY, BN_CLICKED) => {
                // The second half of a hasty double-click means nothing.
                let hasty = |turned: Instant| turned.elapsed() < Duration::from_secs(1);
                match self.state.get() {
                    _ if self.turned.get().is_some_and(hasty) => {}
                    State::Ready => self.start(),
                    _ => self.stop(),
                }
            }
            (LEAVE, BN_CLICKED) => match self.state.get() {
                State::Ready => self.close(),
                _ => self.stop(),
            },
            _ => {}
        }
    }

    /// The player picked a preset: fill the rows it stands for.
    fn preset_chosen(&self) {
        // SAFETY: a list of ours, asked for its chosen line.
        let shown = Preset::from_index(unsafe { SendMessageW(self.preset, CB_GETCURSEL, 0, 0) }.max(0) as usize);
        let mut choices = self.read();
        if shown == Preset::Custom {
            choices.preset = Preset::Custom;
            *self.choices.borrow_mut() = choices;
            self.explain(PRESET_HINT);
            return;
        }
        let used = choices.apply_preset(shown, self.memory, self.screen, self.cpu, self.cores);
        self.write_rows(&choices);
        *self.choices.borrow_mut() = choices;
        if shown == Preset::Auto {
            self.explain(&format!(
                "Auto picked {} for this PC ({:.0} GB card, {} CPU threads). Change any row to fine-tune it.",
                used.label(),
                self.memory.unwrap_or(0.0),
                self.cores
            ));
        } else {
            self.explain(PRESET_HINT);
        }
    }

    /// Puts the choices into the lists, without the change notices a player's
    /// own pick would send.
    fn write_rows(&self, choices: &Choices) {
        if let Some(index) = self.sizes.iter().position(|&s| s == choices.size) {
            choose(self.lists[0], index);
        }
        for (i, _) in QUESTIONS.iter().enumerate() {
            choose(self.lists[1 + i], choices.answers[i]);
        }
    }

    /// The player changed a row by hand: it is no longer a preset.
    fn setting_changed(&self) {
        let mut choices = self.read();
        if choices.preset != Preset::Custom {
            choices.preset = Preset::Custom;
            choose(self.preset, Preset::Custom.index());
            *self.choices.borrow_mut() = choices;
        }
    }

    fn update_button(&self) {
        let offer = self.update_offer.borrow();
        let label = if self.update_installing.get() {
            "Installing update…".into()
        } else if self.update_checking.get() {
            "Checking…".into()
        } else if let Some(offer) = offer.as_ref() {
            format!("Update to {}", offer.version)
        } else {
            "Check for updates".into()
        };
        // Update-state changes and painting are confined to the UI thread.
        unsafe {
            SetWindowTextW(self.update, wide(label).as_ptr());
            EnableWindow(
                self.update,
                i32::from(self.state.get() == State::Ready
                    && !self.update_checking.get()
                    && !self.update_installing.get()),
            );
            InvalidateRect(self.update, null(), 0);
        }
    }

    fn check_update(&self, manual: bool) {
        if self.update_checking.replace(true) {
            return;
        }
        self.update_button();
        let window = self.handle as isize;
        std::thread::spawn(move || send(window as HWND, UPDATE_CHECKED, (manual, update::check())));
    }

    fn update_checked(&self, manual: bool, result: std::io::Result<Option<Offer>>) {
        self.update_checking.set(false);
        match result {
            Ok(offer) => {
                let available = offer.is_some();
                self.update_offer.replace(offer);
                self.update_button();
                if manual && self.state.get() == State::Ready {
                    if available {
                        self.choose_update();
                    } else {
                        self.explain("This launcher is up to date.");
                    }
                }
            }
            Err(error) => {
                self.update_button();
                if manual && self.state.get() == State::Ready
                    && say(self.handle, &format!("Could not check for updates.\n\n{error}\n\nOpen GitHub Releases?"),
                        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2)
                {
                    system::open(update::RELEASES);
                }
            }
        }
    }

    fn choose_update(&self) {
        let Some(offer) = self.update_offer.borrow().clone() else {
            self.check_update(true);
            return;
        };
        if !say(
            self.handle,
            &format!("Install PascalVice {} ({:.1} MiB) in a new folder beside this one?\n\nYour local saves and settings will be copied, and the prepared shaders too if the drive has room. This version will stay installed. The new launcher will open when ready.",
                offer.version, offer.bytes as f64 / 1_048_576.0),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) {
            return;
        }
        if let Err(error) = self.save() {
            say(self.handle, &format!("Could not save your current settings:\n{error}"), MB_ICONERROR);
            return;
        }
        self.installing_update(true);
        self.explain("Downloading and verifying the official GitHub release, then copying your saves and prepared shaders. The copy can take a while.");
        let window = self.handle as isize;
        let folders = self.at.clone();
        std::thread::spawn(move || send(window as HWND, UPDATE_INSTALLED, update::install(&folders, &offer)));
    }

    fn installing_update(&self, installing: bool) {
        self.update_installing.set(installing);
        self.update_button();
        // No game launch or settings edits while the update copies local state.
        unsafe {
            for &control in self
                .lists
                .iter()
                .chain([&self.folder, &self.browse, &self.play, &self.preset])
            {
                EnableWindow(control, i32::from(!installing));
            }
            InvalidateRect(self.play, null(), 0);
        }
    }

    fn update_installed(&self, result: std::io::Result<PathBuf>) {
        self.installing_update(false);
        match result {
            Ok(exe) => {
                self.relaunch.replace(Some(exe));
                self.close();
            }
            Err(error) => {
                self.explain("Update not installed. This copy is still available.");
                if say(self.handle, &format!("{error}\n\nOpen GitHub Releases to update manually?"),
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) {
                    system::open(update::RELEASES);
                }
            }
        }
    }

    /// Draws a part of the window again.
    fn redraw(&self, place: RECT) {
        // SAFETY: a call on our own window from its thread.
        unsafe { InvalidateRect(self.handle, &place, 0) };
    }

    /// Lets the player pick the title's program; whether they did.
    fn browse(&self) -> bool {
        let picked = system::pick(
            self.handle,
            "Where is your copy of the game?",
            engine::GAME,
            &self.read().game,
        );
        let Some(folder) = picked
            .as_deref()
            .map(|p| engine::game_folder(&p.to_string_lossy()))
        else {
            return false;
        };
        // SAFETY: the text ends with a zero and outlives the call.
        unsafe {
            SetWindowTextW(self.folder, wide(&folder).as_ptr());
            SetFocus(self.play);
        }
        true
    }

    /// Play.
    fn start(&self) {
        if self.read().game.as_os_str().is_empty() && !self.browse() {
            return;
        }
        let choices = self.read();
        match obstacle(&self.at, &choices) {
            Some((text, None)) => {
                say(self.handle, &text, MB_ICONWARNING);
                return;
            }
            Some((text, Some(page))) => {
                if say(self.handle, &text, MB_YESNO | MB_ICONWARNING) {
                    system::open(page);
                }
                return;
            }
            None => {}
        }
        if let Err(error) = self.at.make(&choices).and_then(|()| self.save()) {
            let text = format!(
                "PascalVice cannot write to its own folder:\n{}\n\n{error}\n\nMove it to a folder of yours, such as \
                 C:\\Games.",
                self.at.root.display()
            );
            say(self.handle, &text, MB_ICONWARNING);
            return;
        }
        self.busy(true);
        self.stop.store(false, SeqCst);
        let preparing = Arc::new(Together::new());
        *self.preparing.borrow_mut() = preparing.clone();
        let (at, stop, card, window) = (
            self.at.clone(),
            self.stop.clone(),
            self.card.clone(),
            self.handle as isize,
        );
        std::thread::spawn(move || {
            let window = window as HWND;
            let program = at.program();
            let start = Start {
                at: &at,
                choices,
                card,
                stop: &stop,
                preparing: &preparing,
                tell: &|news| send(window, NEWS, news),
                ask: &|question| say(window, question, MB_YESNO | MB_ICONQUESTION),
                elevate: &|argument| system::as_administrator(window, &program, argument),
            };
            send(window, END, start.run());
        });
    }

    fn stop(&self) {
        if self.state.get() == State::Busy && !self.stop.swap(true, SeqCst) {
            self.preparing.borrow().end();
            // SAFETY: a call on our own window from its thread.
            unsafe { EnableWindow(self.play, 0) };
        }
    }

    /// Between Play and the title's window: only Stop can be pressed.
    fn busy(&self, busy: bool) {
        self.state
            .set(if busy { State::Busy } else { State::Ready });
        self.turned.set(Some(Instant::now()));
        self.update_button();
        // SAFETY: calls on our own windows from their thread.
        unsafe {
            SetWindowTextW(self.play, if busy { w!("Stop") } else { w!("Play") });
            EnableWindow(self.play, 1);
            SetFocus(self.play);
            for &control in self
                .lists
                .iter()
                .chain([&self.folder, &self.browse, &self.preset])
            {
                EnableWindow(control, i32::from(!busy));
            }
            if busy {
                SetTimer(self.handle, TICK, 33, None);
            } else {
                KillTimer(self.handle, TICK);
            }
            InvalidateRect(self.play, null(), 0);
            InvalidateRect(self.handle, null(), 1);
        }
        self.progress(None);
        self.explain("");
    }

    /// How much is done, or a bar that only says that something is.
    fn progress(&self, share: Option<(u64, u64)>) {
        self.share.set(share);
        self.redraw(self.bar_place());
    }

    fn news(&self, news: News) {
        match news {
            News::Doing(text, share) if self.state.get() == State::Busy => {
                self.explain(&text);
                self.progress(share);
            }
            News::Doing(..) => {}
            News::DeclinedAdmin => {
                self.choices.borrow_mut().declined_admin = true;
                let _ = self.save();
            }
            News::Playing => {
                self.state.set(State::Playing);
                // SAFETY: a call on our own window from its thread.
                unsafe { ShowWindow(self.handle, SW_HIDE) };
            }
        }
    }

    fn ended(&self, end: End) {
        self.busy(false);
        if self.leave.get() || matches!(end, End::Quit) {
            // SAFETY: a call on our own window from its thread.
            unsafe { DestroyWindow(self.handle) };
            return;
        }
        // SAFETY: calls on our own window from its thread.
        unsafe {
            ShowWindow(self.handle, SW_SHOW);
            SetForegroundWindow(self.handle);
        }
        let stopped = matches!(end, End::CardStopped(_));
        match end {
            End::Quit => {}
            End::Stopped => self.explain("Stopped. The shaders prepared so far are kept."),
            End::Failed(text, false) => {
                say(self.handle, &text, MB_ICONERROR);
            }
            End::Failed(text, true) | End::CardStopped(text) => {
                let text =
                    format!("{text}\n\nThe files in the folder logs may tell more. Open it?");
                if say(self.handle, &text, MB_YESNO | MB_ICONERROR) {
                    system::open(self.at.logs());
                }
            }
        }
        if stopped && say(self.handle, GUARD, MB_YESNO | MB_ICONQUESTION) {
            choose(self.lists[1 + HANG_GUARD], GUARDED);
            if self.save().is_ok() {
                self.explain("Hang workaround is on from the next start. Its row turns it off again.");
            }
        }
    }

    fn close(&self) {
        if self.update_installing.get() {
            self.explain("Please wait for the update to finish. The previous install is kept.");
            return;
        }
        if self.state.get() == State::Busy {
            self.leave.set(true);
            return self.stop();
        }
        if self.state.get() == State::Ready {
            let _ = self.save();
        }
        // SAFETY: a call on our own window from its thread.
        unsafe { DestroyWindow(self.handle) };
    }

    /// The head of the window, with the name laid on it, for this size.
    fn head(&self, w: i32, h: i32) -> std::cell::Ref<'_, Option<(i32, i32, Vec<u32>)>> {
        let fresh = matches!(&*self.head.borrow(), Some((hw, hh, _)) if (*hw, *hh) == (w, h));
        if !fresh {
            let mut pixels = art::header(w, h);
            let pad = self.px(12);
            // SAFETY: the font is ours and alive.
            let (mask, mw) = unsafe { letters(self.fonts.get()[1], NAME, pad) };
            art::stamp(
                &mut pixels,
                w,
                &mask,
                mw,
                self.px(EDGE - 2) - pad,
                self.px(16) - pad,
                self.px(2).max(1),
            );
            *self.head.borrow_mut() = Some((w, h, pixels));
        }
        self.head.borrow()
    }

    fn paint(&self) {
        let mut paint = PAINTSTRUCT::default();
        // SAFETY: the usual pair; `paint` outlives both.
        unsafe {
            let to = BeginPaint(self.handle, &mut paint);
            let (w, h) = (self.px(WIDTH), self.px(HEAD));
            if let Some((_, _, pixels)) = &*self.head(w, h) {
                picture(to, 0, 0, w, h, pixels);
            }
            let [_, _, line, _] = self.fonts.get();
            // "by chea.to/ausbloke", which opens the page, then what this is.
            let mut link = RECT {
                left: self.px(EDGE),
                top: self.px(84),
                right: w,
                bottom: self.px(104),
            };
            let by: Vec<u16> = BY.encode_utf16().collect();
            let old = SelectObject(to, line);
            DrawTextW(
                to,
                by.as_ptr(),
                by.len() as i32,
                &mut link,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(to, old);
            link.bottom = self.px(104);
            link.top = self.px(84);
            self.link.set(link);
            write(to, line, BY, link, DT_LEFT, art::SKY);

            // The field around the game folder's text.
            let field = self.folder_field();
            let (line_width, corner) = self.line();
            let enabled = IsWindowEnabled(self.folder) != 0;
            let edge = if GetFocus() == self.folder {
                art::ROYAL
            } else if self.hot.get() == self.folder {
                art::EDGE_HOT
            } else {
                art::EDGE
            };
            let (fw, fh) = (field.right - field.left, field.bottom - field.top);
            let fill = if enabled { art::PANEL } else { art::PANEL_OFF };
            let pixels = art::field(fw, fh, art::INK, fill, edge, corner, line_width);
            picture(to, field.left, field.top, fw, fh, &pixels);

            // Light around Play.
            let around = self.glow_place();
            let (gw, gh) = (around.right - around.left, around.bottom - around.top);
            let pixels = art::glow(gw, gh, self.px(SPREAD), self.glow_strength());
            picture(to, around.left, around.top, gw, gh, &pixels);
            // What this is, under Play.
            let about = concat!(
                "PascalVice  ·  for GTX 10 cards  ·  v",
                env!("CARGO_PKG_VERSION")
            );
            let under = self.rect(EDGE, HEIGHT - 19, WIDTH - 2 * EDGE, 17);
            write(to, line, about, under, DT_CENTER, art::MUTED);

            if self.state.get() == State::Busy {
                let place = self.bar_place();
                let (bw, bh) = (place.right - place.left, place.bottom - place.top);
                let share = self
                    .share
                    .get()
                    .map(|(done, all)| done as f32 / all.max(1) as f32);
                let phase = self.phase.get() as f32 / 70.0;
                picture(to, place.left, place.top, bw, bh, &art::bar(bw, bh, share, phase));
            }
            EndPaint(self.handle, &paint);
        }
    }

    /// A list, closed: its field, what is chosen in it and an arrow.
    fn paint_list(&self, list: HWND) {
        let mut paint = PAINTSTRUCT::default();
        // SAFETY: the usual pair on a list of ours; the buffers outlive the
        // calls that fill them.
        unsafe {
            let to = BeginPaint(list, &mut paint);
            let mut place = RECT::default();
            GetClientRect(list, &mut place);
            let (w, h) = (place.right, place.bottom);
            let enabled = IsWindowEnabled(list) != 0;
            let edge = if GetFocus() == list {
                art::ROYAL
            } else if self.hot.get() == list && enabled {
                art::EDGE_HOT
            } else {
                art::EDGE
            };
            let (line, corner) = self.line();
            let fill = if enabled { art::PANEL } else { art::PANEL_OFF };
            let mut pixels = art::field(w, h, art::INK, fill, edge, corner, line);
            let arrow = if enabled { art::SKY } else { art::DIM };
            let size = self.px(4) as f32;
            art::chevron(
                &mut pixels,
                w,
                (w - self.px(15)) as f32,
                h as f32 / 2.0,
                size,
                arrow,
                line * 1.6,
            );
            picture(to, 0, 0, w, h, &pixels);
            let chosen = SendMessageW(list, CB_GETCURSEL, 0, 0);
            if chosen >= 0 {
                let mut text = [0u16; 512];
                let length = SendMessageW(list, CB_GETLBTEXTLEN, chosen as usize, 0);
                if length >= 0 && (length as usize) < text.len() {
                    SendMessageW(list, CB_GETLBTEXT, chosen as usize, text.as_mut_ptr() as LPARAM);
                    let text = String::from_utf16_lossy(&text[..length as usize]);
                    let place = RECT {
                        left: self.px(10),
                        top: 0,
                        right: w - self.px(28),
                        bottom: h,
                    };
                    let colour = if enabled { art::TEXT } else { art::DIM };
                    write(to, self.fonts.get()[0], &text, place, DT_LEFT | DT_END_ELLIPSIS, colour);
                }
            }
            EndPaint(list, &paint);
        }
    }

    fn draw(&self, item: &DRAWITEMSTRUCT) {
        match item.CtlType {
            ODT_BUTTON if item.CtlID as usize == PLAY => self.draw_play(item),
            ODT_BUTTON => self.draw_browse(item),
            ODT_COMBOBOX if item.itemState & ODS_COMBOBOXEDIT != 0 => {
                // The closed list draws itself in full; see `paint_list`.
                // SAFETY: a call on a list of ours from its thread.
                unsafe { InvalidateRect(item.hwndItem, null(), 0) };
            }
            ODT_COMBOBOX if item.itemID != u32::MAX => self.draw_line(item),
            _ => {}
        }
    }

    /// A line of an opened list.
    fn draw_line(&self, item: &DRAWITEMSTRUCT) {
        let chosen = item.itemState & ODS_SELECTED != 0;
        // SAFETY: drawing on what the list gave us; the buffer outlives the
        // calls that fill it.
        unsafe {
            let brush = self.brushes[if chosen { 3 } else { 1 }];
            FillRect(item.hDC, &item.rcItem, brush);
            let mut text = [0u16; 512];
            let length = SendMessageW(item.hwndItem, CB_GETLBTEXTLEN, item.itemID as usize, 0);
            if length < 0 || length as usize >= text.len() {
                return;
            }
            SendMessageW(
                item.hwndItem,
                CB_GETLBTEXT,
                item.itemID as usize,
                text.as_mut_ptr() as LPARAM,
            );
            let text = String::from_utf16_lossy(&text[..length as usize]);
            let place = RECT {
                left: item.rcItem.left + self.px(10),
                right: item.rcItem.right - self.px(6),
                ..item.rcItem
            };
            let colour = if chosen { art::ICE } else { art::TEXT };
            write(item.hDC, self.fonts.get()[0], &text, place, DT_LEFT | DT_END_ELLIPSIS, colour);
        }
    }

    /// How strong the light around Play is now.
    fn glow_strength(&self) -> f32 {
        // SAFETY: a plain call from the window's thread.
        let focused = unsafe { GetFocus() } == self.play;
        if self.state.get() == State::Busy {
            0.6
        } else if self.hot.get() == self.play || focused {
            0.55
        } else {
            0.3
        }
    }

    fn draw_play(&self, item: &DRAWITEMSTRUCT) {
        let has = |state| item.itemState & state != 0;
        let place = item.rcItem;
        let (w, h) = (place.right - place.left, place.bottom - place.top);
        let enabled = !has(ODS_DISABLED);
        // What is behind the round corners: the light around the button.
        let spread = self.px(SPREAD);
        let (gw, gh) = (w + 2 * spread, h + 2 * spread);
        let light = art::glow(gw, gh, spread, self.glow_strength());
        let back: Vec<u32> = (0..h)
            .flat_map(|y| {
                let from = ((y + spread) * gw + spread) as usize;
                light[from..from + w as usize].to_vec()
            })
            .collect();
        let face = art::button(
            w,
            h,
            &back,
            has(ODS_SELECTED),
            enabled,
            self.hot.get() == self.play,
            has(ODS_FOCUS) && !has(ODS_NOFOCUSRECT),
        );
        let text = if self.state.get() == State::Ready {
            "PLAY"
        } else {
            "STOP"
        };
        let colour = if enabled { art::ICE } else { art::DIM };
        // SAFETY: drawing on what the button gave us.
        unsafe {
            picture(item.hDC, 0, 0, w, h, &face);
            write(item.hDC, self.fonts.get()[3], text, place, DT_CENTER, colour);
        }
    }

    fn draw_browse(&self, item: &DRAWITEMSTRUCT) {
        let has = |state| item.itemState & state != 0;
        let place = item.rcItem;
        let (w, h) = (place.right - place.left, place.bottom - place.top);
        let enabled = !has(ODS_DISABLED);
        let edge = if has(ODS_FOCUS) {
            art::ROYAL
        } else if self.hot.get() == item.hwndItem && enabled {
            art::EDGE_HOT
        } else {
            art::EDGE
        };
        let fill = if has(ODS_SELECTED) {
            art::EDGE
        } else if enabled {
            art::PANEL
        } else {
            art::PANEL_OFF
        };
        let (line, corner) = self.line();
        let face = art::field(w, h, art::INK, fill, edge, corner, line);
        let colour = if enabled { art::TEXT } else { art::DIM };
        // SAFETY: drawing on what the button gave us.
        unsafe {
            picture(item.hDC, 0, 0, w, h, &face);
            let mut label = [0; 80];
            let len = GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32);
            let label = String::from_utf16_lossy(&label[..len.max(0) as usize]);
            write(item.hDC, self.fonts.get()[0], &label, place, DT_CENTER, colour);
        }
    }

    /// The mouse came onto a control or left it.
    fn hover(&self, control: HWND, on: bool) {
        // SAFETY: calls on our own windows from their thread.
        unsafe {
            if on {
                if self.hot.get() == control {
                    return;
                }
                self.hot.set(control);
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: control,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
            } else if self.hot.get() == control {
                self.hot.set(null_mut());
            } else {
                return;
            }
            InvalidateRect(control, null(), 0);
        }
        if control == self.play {
            self.redraw(self.glow_place());
        }
    }

    /// Whether the mouse, `at` in the window, is on "by chea.to/ausbloke".
    fn on_link(&self, at: POINT) -> bool {
        // SAFETY: both outlive the call.
        unsafe { PtInRect(&self.link.get(), at) != 0 }
    }
}

/// A dark title bar, and chea.to's colours on it where Windows allows.
///
/// # Safety
/// `window` must be a window.
unsafe fn dark_frame(window: HWND) {
    let set = |what: i32, value: u32| {
        // SAFETY: the value outlives the call; Windows that do not know a
        // setting say so and change nothing.
        unsafe {
            DwmSetWindowAttribute(
                window,
                what as u32,
                (&raw const value).cast::<c_void>(),
                size_of::<u32>() as u32,
            );
        }
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    set(DWMWA_CAPTION_COLOR, swap(art::INK));
    set(DWMWA_TEXT_COLOR, swap(art::TEXT));
    set(DWMWA_BORDER_COLOR, swap(art::DEEP));
}

/// Red and blue the other way round: Windows' colours and ours.
const fn swap(colour: u32) -> COLORREF {
    ((colour & 255) << 16) | (colour & 0xff00) | ((colour >> 16) & 255)
}

/// How much `text` in `font` covers each pixel, with `pad` pixels free all
/// round, and how wide the picture is.
///
/// # Safety
/// `font` must be a font.
unsafe fn letters(font: HFONT, text: &str, pad: i32) -> (Vec<u8>, i32) {
    let text: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: a device context and a picture of our own, let go of at the
    // end; the picture's pixels are read before then.
    unsafe {
        let to = CreateCompatibleDC(null_mut());
        let old_font = SelectObject(to, font);
        let mut size = RECT::default();
        DrawTextW(
            to,
            text.as_ptr(),
            text.len() as i32,
            &mut size,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        // Slanted letters reach past what DrawText measures.
        let (w, h) = (size.right + 2 * pad + size.bottom / 3, size.bottom + 2 * pad);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = null_mut();
        let picture = CreateDIBSection(to, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut mask = vec![0u8; (w * h) as usize];
        if !picture.is_null() && !bits.is_null() {
            let old = SelectObject(to, picture);
            SetBkMode(to, TRANSPARENT as i32);
            SetTextColor(to, 0x00ff_ffff);
            let mut place = RECT {
                left: pad,
                top: pad,
                right: w,
                bottom: h,
            };
            DrawTextW(
                to,
                text.as_ptr(),
                text.len() as i32,
                &mut place,
                DT_LEFT | DT_TOP | DT_SINGLELINE | DT_NOPREFIX,
            );
            GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), (w * h) as usize);
            for (to, &from) in mask.iter_mut().zip(pixels) {
                *to = ((from >> 8) & 255) as u8;
            }
            SelectObject(to, old);
            DeleteObject(picture);
        }
        SelectObject(to, old_font);
        DeleteDC(to);
        (mask, w)
    }
}

/// # Safety
/// `to` must be a device context to draw on.
unsafe fn picture(to: HDC, x: i32, y: i32, w: i32, h: i32, pixels: &[u32]) {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // the top row first
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(pixels.len(), (w * h) as usize);
    // SAFETY: `info` describes `pixels`, which outlive the call.
    unsafe {
        SetDIBitsToDevice(
            to,
            x,
            y,
            w as u32,
            h as u32,
            0,
            0,
            0,
            h as u32,
            pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
        );
    }
}

/// Letters in `colour` (`0xRRGGBB`).
///
/// # Safety
/// `to` must be a device context to draw on, and `font` a font.
unsafe fn write(to: HDC, font: HFONT, text: &str, mut place: RECT, how: u32, colour: u32) {
    let text: Vec<u16> = text.encode_utf16().collect();
    let how = how | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
    // SAFETY: the text is as long as said; the old font goes back at the end.
    unsafe {
        let old = SelectObject(to, font);
        SetBkMode(to, TRANSPARENT as i32);
        SetTextColor(to, swap(colour));
        DrawTextW(to, text.as_ptr(), text.len() as i32, &mut place, how);
        SelectObject(to, old);
    }
}

fn add(list: HWND, text: &str) {
    // SAFETY: the text ends with a zero and outlives the call.
    unsafe { SendMessageW(list, CB_ADDSTRING, 0, wide(text).as_ptr() as LPARAM) };
}

fn choose(list: HWND, line: usize) {
    // SAFETY: a plain message to a list of ours.
    unsafe { SendMessageW(list, CB_SETCURSEL, line, 0) };
}

/// Hands something to the window's thread.
fn send<T>(window: HWND, message: u32, what: T) {
    let what = Box::into_raw(Box::new(what));
    // SAFETY: the window's thread takes the box back; if there is none any
    // more, this one does.
    unsafe {
        if PostMessageW(window, message, 0, what as LPARAM) == 0 {
            drop(Box::from_raw(what));
        }
    }
}

/// The window behind a control, once it has been made.
///
/// # Safety
/// As for `procedure`.
unsafe fn window_of<'a>(control: HWND) -> Option<&'a Window> {
    // SAFETY: see `procedure`.
    unsafe { (GetWindowLongPtrW(GetParent(control), GWLP_USERDATA) as *const Window).as_ref() }
}

/// What the lists and buttons do besides what Windows has them do: the mouse
/// over them lights them, and the lists draw themselves.
unsafe extern "system" fn control_procedure(
    handle: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: as in `procedure`.
    let Some(window) = (unsafe { window_of(handle) }) else {
        // SAFETY: what Windows gave us, handed on.
        return unsafe { DefSubclassProc(handle, message, wparam, lparam) };
    };
    let list = window.lists.contains(&handle) || window.preset == handle;
    match message {
        WM_MOUSEMOVE => window.hover(handle, true),
        WM_MOUSELEAVE => window.hover(handle, false),
        WM_PAINT if list => {
            window.paint_list(handle);
            return 0;
        }
        WM_ERASEBKGND if list => return 1,
        _ => {}
    }
    // SAFETY: what Windows gave us, handed on.
    let result = unsafe { DefSubclassProc(handle, message, wparam, lparam) };
    let changes = matches!(
        message,
        WM_SETFOCUS
            | WM_KILLFOCUS
            | WM_ENABLE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_KEYDOWN
            | WM_MOUSEWHEEL
            | CB_SETCURSEL
    );
    if list && changes {
        // SAFETY: a call on a list of ours from its thread.
        unsafe { InvalidateRect(handle, null(), 0) };
    }
    result
}

unsafe extern "system" fn procedure(
    handle: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the pointer is that of `open`'s window, or null before it is
    // set. Only this thread uses it, and only through a shared reference.
    let window = unsafe { (GetWindowLongPtrW(handle, GWLP_USERDATA) as *const Window).as_ref() };
    let Some(window) = window else {
        // SAFETY: what Windows gave us, handed on.
        return unsafe { DefWindowProcW(handle, message, wparam, lparam) };
    };
    let at = POINT {
        x: (lparam & 0xffff) as i16 as i32,
        y: ((lparam >> 16) & 0xffff) as i16 as i32,
    };
    match message {
        WM_PAINT => window.paint(),
        WM_DRAWITEM => {
            // SAFETY: Windows gives this message with such a structure.
            window.draw(unsafe { &*(lparam as *const DRAWITEMSTRUCT) });
            return 1;
        }
        WM_MEASUREITEM => {
            // SAFETY: Windows gives this message with such a structure.
            let item = unsafe { &mut *(lparam as *mut MEASUREITEMSTRUCT) };
            item.itemHeight = window.px(LINE - 2) as u32;
            return 1;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let from = lparam as HWND;
            let (colour, back, brush) = if from == window.folder {
                // SAFETY: a call on a control of ours.
                if unsafe { IsWindowEnabled(from) } != 0 {
                    (art::TEXT, art::PANEL, 1)
                } else {
                    (art::DIM, art::PANEL_OFF, 2)
                }
            } else if message == WM_CTLCOLORLISTBOX {
                (art::TEXT, art::PANEL, 1)
            } else if from == window.hint {
                (art::MUTED, art::INK, 0)
            } else {
                (art::LABEL, art::INK, 0)
            };
            // SAFETY: the device context is the control's, for this message.
            return unsafe {
                SetTextColor(wparam as HDC, swap(colour));
                SetBkColor(wparam as HDC, swap(back));
                window.brushes[brush] as LRESULT
            };
        }
        WM_SETCURSOR if wparam as HWND == handle => {
            let mut point = POINT::default();
            // SAFETY: calls on our own window; `point` outlives them.
            unsafe {
                GetCursorPos(&mut point);
                ScreenToClient(handle, &mut point);
                if window.on_link(point) {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                    return 1;
                }
                return DefWindowProcW(handle, message, wparam, lparam);
            }
        }
        WM_LBUTTONUP if window.on_link(at) => system::open(PAGE),
        WM_TIMER if wparam == TICK => {
            window.phase.set(window.phase.get().wrapping_add(1));
            if window.state.get() == State::Busy && window.share.get().is_none() {
                window.redraw(window.bar_place());
            }
        }
        WM_COMMAND => window.command(wparam & 0xffff, (wparam >> 16) as u32 & 0xffff),
        // Enter is Play, wherever the focus is.
        DM_GETDEFID => return (DC_HASDEFID << 16) | IDOK as isize,
        WM_ACTIVATE => {
            // The control that had the focus gets it back with the window.
            // SAFETY: calls on our own windows from their thread.
            unsafe {
                if wparam as u32 & 0xffff == WA_INACTIVE {
                    window.focus.set(GetFocus());
                } else if !window.focus.get().is_null() {
                    SetFocus(window.focus.get());
                }
            }
        }
        WM_DPICHANGED => {
            // SAFETY: Windows gives this message with the place it suggests.
            let to = unsafe { &*(lparam as *const RECT) };
            window.fit((wparam & 0xffff) as u32, Some((to.left, to.top)));
        }
        // SAFETY: `send` made both boxes, and each message comes once.
        NEWS => window.news(*unsafe { Box::from_raw(lparam as *mut News) }),
        // SAFETY: as above.
        END => window.ended(*unsafe { Box::from_raw(lparam as *mut End) }),
        // SAFETY: as above.
        FOUND => window.found(*unsafe { Box::from_raw(lparam as *mut Option<std::path::PathBuf>) }),
        UPDATE_CHECKED => {
            let (manual, result) =
                *unsafe { Box::from_raw(lparam as *mut (bool, std::io::Result<Option<Offer>>)) };
            window.update_checked(manual, result);
        }
        UPDATE_INSTALLED => {
            window.update_installed(*unsafe { Box::from_raw(lparam as *mut std::io::Result<PathBuf>) });
        }
        WM_CLOSE => window.close(),
        // SAFETY: ends the loop in `open`.
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        // SAFETY: what Windows gave us, handed on.
        _ => return unsafe { DefWindowProcW(handle, message, wparam, lparam) },
    }
    0
}
