//! The engine beside the launcher: what it needs, what it is given, and how
//! its shaders are prepared and the title is started.

use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

use crate::choices::{Choices, Size};

/// The title's program, as its folder has it.
pub const GAME: &str = "game_scarlett_master.exe";
/// The title's shaders, beside it.
const SHADERS: &str = "shaders.rpf";
pub const ANSWERS: &str = "PascalVice.ini";

/// Everything beside `vice.exe`.
pub struct Folders {
    pub root: PathBuf,
}

/// What the engine cannot do without, below `engine\`.
const PARTS: [&str; 9] = [
    "vodka.exe",
    "d3d12.dll",
    "SDL3.dll",
    "ambient-live.txt",
    r"D3D12\D3D12Core.dll",
    r"fsr\amd_fidelityfx_loader_dx12.dll",
    r"fsr\amd_fidelityfx_upscaler_dx12.dll",
    r"meshemu\tools\meshemu-conv.exe",
    r"meshemu\tools\dxcompiler.dll",
];

/// The settings the measurements were made with, whatever the player
/// chooses. An option given this way is locked in the engine's own menu
/// (F10); what a player may want to change there is in [`FIRST_SETTINGS`].
const SWITCHES: [(&str, &str); 31] = [
    // The picture.
    ("LARP_UPSCALER", "fsr"),
    ("LARP_SHARPENING", "off"),
    ("LARP_FORCE_ANISO", "8"),
    ("LARP_ANISO_16", "0"),
    ("LARP_MIP_BIAS", "0"),
    ("LARP_SECONDARY_MIP_BIAS", "off"),
    ("LARP_RAIN_FIX", "1"),
    // Generated frames, and the pace of the real ones.
    ("LARP_FRAME_GENERATOR", "mvfg"),
    ("LARP_FG_HUDLESS", "1"),
    ("LARP_FG_TURN_RESET", "8"),
    // At 14-20 fps a fixed 8 degrees a frame resets on every quick turn;
    // 400 deg/s scales it with the frame (deVIant-2's setting).
    ("LARP_FG_TURN_RESET_RATE", "400"),
    ("LARP_FRAME_RATE", "60"),
    ("LARP_REFLEX", "boost"),
    // Below 15 fps the title would run in slow motion: 10 fps here.
    ("LARP_SIM_STEP_CAP_MS", "100"),
    // Indirect light without ray tracing, tuned by `ambient-live.txt`, and
    // without the three programs that would look for ray-traced light.
    ("LARP_AMBIENT", "0.8"),
    ("LARP_AMBIENT_ASIDE", "1"),
    ("LARP_AMBIENT_SPECULAR", "0"),
    ("LARP_AMBIENT_STABLE", "1"),
    ("LARP_AMBIENT_SHADE", "0"),
    (
        "LARP_SKIP_PIPELINES",
        "f22a76fcb967ee59,b58eb3ca6ee46427,f607780aa8e502d0",
    ),
    // Memory: small buffers side by side, pipelines made when needed.
    ("LARP_TIGHT_ALIGNMENT", "1"),
    ("LARP_LAZY_PIPELINES", "1"),
    ("LARP_PIPELINE_WORKERS", "4"),
    ("LARP_PRELOAD_THREADS", "4"),
    ("LARP_IN_WORLD_PIPELINE_WORKERS", "2"),
    // Loading while driving.
    ("LARP_THIN_BOOST", "highest"),
    ("LARP_SMOOTH_STREAM_PACE", "1"),
    // The rest: keyboard or pad symbols, no opening films, and notes in the
    // log about long frames and late loading.
    ("LARP_PROMPTS", "auto"),
    ("LARP_SKIP_INTRO", "1"),
    ("LARP_HITCH_MS", "70"),
    ("LARP_STREAM_SCORE", "1"),
];

/// Worker pins that are kept on small PCs and left to the engine on big ones.
const FIXED_WORKER_SWITCHES: [&str; 3] = [
    "LARP_PIPELINE_WORKERS",
    "LARP_PRELOAD_THREADS",
    "LARP_IN_WORLD_PIPELINE_WORKERS",
];

/// On 16+ logical processors and >= 32 GiB RAM the engine's own worker plan
/// scales with the machine (up to 24 startup/hold and 3 in-world pipeline
/// workers on 32 threads / 256 GiB), so the small-PC pins are left out.
fn use_fixed_worker_switches(logical: usize, ram_gib: Option<u64>) -> bool {
    !(logical >= 16 && ram_gib.is_some_and(|gb| gb >= 32))
}

/// The section of the engine's settings that has all the rows the launcher
/// suggests a value for.
const ROWS_IN: &str = "[picture]";

/// The value of `key` in the text of an ini file; the last line counts, as in
/// the engine.
fn ini_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| name.trim().trim_start_matches('\u{feff}') == key)
        .map(|(_, value)| value.trim())
        .last()
}

/// The text with `key` set to `value`: in place, or as a new line in `section`.
fn ini_with(text: &str, section: &str, key: &str, value: &str) -> String {
    let end = if text.contains("\r\n") || text.is_empty() { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let line = format!("{key} = {value}");
    let is_key = |l: &String| l.split_once('=').is_some_and(|(name, _)| name.trim() == key);
    if let Some(at) = lines.iter().rposition(is_key) {
        lines[at] = line;
    } else if let Some(at) = lines
        .iter()
        .position(|l| l.trim().trim_start_matches('\u{feff}') == section)
    {
        lines.insert(at + 1, line);
    } else {
        lines.extend([section.to_owned(), line]);
    }
    lines.join(end) + end
}

/// What the note on the prepared shaders ends with if there were converted 3D
/// models too.
const MODELS: &str = " with 3D models";

/// The engine's own settings file at the first start, in the values it was
/// measured with. From then on it belongs to the engine's menu (F10).
const FIRST_SETTINGS: &str = "; Change these in the game with F10.\r\n\
[picture]\r\n\
motion_blur = off\r\n\
depth_of_field = off\r\n\
vignette = off\r\n\
aim_vignette = off\r\n\
dark_edges = off\r\n\
heat_haze = off\r\n\
lighting_preset = file\r\n\
[untested]\r\n\
tex_lod_scale_global = 1.5\r\n\
max_tex_upgrades_per_frame = 10\r\n\
world_height_shadow_quality = 2\r\n\
shadow_long_shadows = on\r\n";

/// Whether this CPU runs AVX2 and FMA, which `vodka.exe` is built to use.
fn avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

/// The x86-64-v3 features `vodka.exe` is built to use.
pub(crate) fn cpu_v3() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("bmi2")
            && std::arch::is_x86_feature_detected!("lzcnt")
            && std::arch::is_x86_feature_detected!("movbe")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

/// The x86-64-v2 features `vodka-v2.exe` is built to use.
pub(crate) fn cpu_v2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("sse4.2")
            && std::arch::is_x86_feature_detected!("popcnt")
            && std::arch::is_x86_feature_detected!("ssse3")
            && std::arch::is_x86_feature_detected!("cmpxchg16b")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

/// Whether the title's AVX1 translated files (`victory-ivb-*`) can run here: they are lowered to
/// AVX1 + SSE4.2 + POPCNT + AES-NI.
pub(crate) fn cpu_for_translation() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx")
            && std::arch::is_x86_feature_detected!("sse4.2")
            && std::arch::is_x86_feature_detected!("popcnt")
            && std::arch::is_x86_feature_detected!("aes")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

/// Whether the title's Core 2 translated files (`victory-core2-*`) can run here: they are
/// lowered to SSE4.1, so they need a Penryn (2008) or later: SSE4.1, SSSE3, SSE3, SSE2.
pub(crate) fn cpu_for_core2_translation() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("sse4.1")
            && std::arch::is_x86_feature_detected!("ssse3")
            && std::arch::is_x86_feature_detected!("sse3")
            && std::arch::is_x86_feature_detected!("sse2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

impl Folders {
    pub fn engine(&self) -> PathBuf {
        self.root.join("engine")
    }
    /// The engine: `vodka.exe`, built for x86-64-v3 (AVX2, FMA); on a CPU without
    /// those `vodka-v2.exe` beside it (x86-64-v2); and for CPUs older than that
    /// `vodka-v1.exe` (plain x86-64, SSE2 only: Core 2 and earlier), each when present.
    pub fn program(&self) -> PathBuf {
        let v3 = self.engine().join("vodka.exe");
        let v2 = self.engine().join("vodka-v2.exe");
        let v1 = self.engine().join("vodka-v1.exe");
        // VICE_ENGINE=v1, v2 or v3 picks one by hand (to test the fallback, or if detection is wrong).
        match std::env::var("VICE_ENGINE").unwrap_or_default().trim() {
            "v1" if v1.is_file() => return v1,
            "v2" if v2.is_file() => return v2,
            "v3" => return v3,
            _ => {}
        }
        if cpu_v3() {
            v3
        } else if v2.is_file() && cpu_v2() {
            v2
        } else if v1.is_file() {
            v1
        } else if v2.is_file() {
            v2
        } else {
            v3
        }
    }
    /// Save in the current format; keep earlier settings files as backups.
    pub fn answers(&self) -> PathBuf {
        self.root.join(ANSWERS)
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    /// What the engine wrote to its error output: its log, and the reason if
    /// it gave up. Kept after a run that went wrong.
    pub fn errors(&self) -> PathBuf {
        self.logs().join("errors.log")
    }
    /// The same of a preparation, with the rest of what it wrote.
    pub fn preparation(&self) -> PathBuf {
        self.logs().join("prepare.log")
    }
    /// Where the engine keeps what it makes: beside `vice.exe`, or where a
    /// line of the player's own in `vice.ini` says. The engine reads such a
    /// path from its own folder.
    fn place(&self, choices: &Choices, switch: &str, beside: &str) -> PathBuf {
        let own = choices.extras.iter().rfind(|(name, _)| name == switch);
        own.map_or_else(
            || self.root.join(beside),
            |(_, path)| self.engine().join(path),
        )
    }
    pub fn cache(&self, choices: &Choices) -> PathBuf {
        self.place(choices, "LARP_CACHE_DIR", "cache")
    }
    /// Whether the title's own code must be translated for this processor: it
    /// needs AVX2 too. `LARP_IVB` in the answers decides it by hand, as in the
    /// engine (`larp_loader::needs_translated_images`).
    pub fn needs_translation(&self, choices: &Choices) -> bool {
        let own = choices.extras.iter().rfind(|(name, _)| name == "LARP_IVB");
        match own.map(|(_, value)| value.trim()) {
            Some("1") => true,
            Some("0") => false,
            _ => !avx2(),
        }
    }
    /// The translator and the Python it runs in, both part of the download.
    fn translator(&self) -> (PathBuf, PathBuf) {
        let folder = self.root.join("tools").join("ivb");
        (folder.join("python").join("python.exe"), folder.join("aot_patch_pe.py"))
    }
    pub fn has_translator(&self) -> bool {
        let (python, script) = self.translator();
        python.is_file() && script.is_file()
    }
    /// What the translator wrote.
    pub fn translation(&self) -> PathBuf {
        self.logs().join("translate.log")
    }
    /// Translates the title's programs for a processor without AVX2. What is
    /// there for this copy of the title is kept, so later starts, and the first
    /// after an update of the title, need nothing else.
    pub fn translate(&self, choices: &Choices) -> io::Result<Child> {
        let (python, script) = self.translator();
        let target = if cpu_for_translation() { "ivb" } else { "core2" };
        Command::new(python)
            .arg("-B")
            .arg(script)
            .arg("--target")
            .arg(target)
            .arg("--game-dir")
            .arg(&choices.game)
            .arg("--out-dir")
            .arg(self.cache(choices).join("images"))
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(fs::File::create(self.translation())?)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
    }
    fn data(&self, choices: &Choices) -> PathBuf {
        self.place(choices, "LARP_DATA_DIR", "data")
    }
    fn settings(&self, choices: &Choices) -> PathBuf {
        self.data(choices).join("7952987A").join("settings.ini")
    }

    /// A current config takes precedence, even if deliberately empty.
    pub fn read_answers(&self) -> io::Result<Vec<u8>> {
        for name in [ANSWERS, "PascalVODKA.ini", "vice.ini"] {
            match fs::read(self.root.join(name)) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                result => return result,
            }
        }
        Ok(Vec::new())
    }

    pub fn answered(&self) -> String {
        let bytes = self.read_answers().unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// The parts of the engine that are not there.
    pub fn missing(&self) -> Vec<&'static str> {
        let engine = self.engine();
        let mut missing: Vec<_> = PARTS
            .into_iter()
            .filter(|p| !engine.join(p).is_file())
            .collect();
        if fs::read_dir(engine.join("shader-replace")).map_or(0, Iterator::count) == 0 {
            missing.push("shader-replace");
        }
        missing
    }

    /// Makes the folders a run writes to and, at the first start, the
    /// engine's settings.
    pub fn make(&self, choices: &Choices) -> io::Result<()> {
        for folder in [self.cache(choices), self.data(choices), self.logs()] {
            fs::create_dir_all(folder)?;
        }
        let settings = self.settings(choices);
        if !settings.exists() {
            fs::create_dir_all(settings.parent().expect("a file in a folder"))?;
            fs::write(&settings, FIRST_SETTINGS)?;
        }
        self.suggest(choices)
    }

    /// The values the launcher last wrote into the engine's settings.
    fn suggested(&self, choices: &Choices) -> PathBuf {
        self.data(choices).join("launcher-rows.ini")
    }

    /// Writes the answers that F10 has a row for into the engine's settings:
    /// only those that are new since the last start, so that a change made in
    /// the game stays until the player gives another answer here.
    fn suggest(&self, choices: &Choices) -> io::Result<()> {
        let (settings, note) = (self.settings(choices), self.suggested(choices));
        // A stray byte in a comment is no reason not to start.
        let mut text = String::from_utf8_lossy(&fs::read(&settings)?).into_owned();
        let mut last = fs::read_to_string(&note).unwrap_or_default();
        let (text_was, last_was) = (text.clone(), last.clone());
        let given = self.switches(choices);
        for (key, value) in choices.rows(given.iter().map(|(k, v)| (k.as_str(), v.as_str()))) {
            if ini_value(&last, key) != Some(value.as_str()) || ini_value(&text, key).is_none() {
                text = ini_with(&text, ROWS_IN, key, &value);
                last = ini_with(&last, "[given]", key, &value);
            }
        }
        if text != text_was {
            // Whole or not at all: the file also has the player's own settings.
            let new = settings.with_extension("ini.new");
            fs::write(&new, text)?;
            fs::rename(new, settings)?;
        }
        if last != last_was {
            fs::write(note, last)?;
        }
        Ok(())
    }

    /// The answers with what the player changed in the game since the last start.
    pub fn followed(&self, mut choices: Choices) -> Choices {
        let text = fs::read_to_string(self.settings(&choices)).unwrap_or_default();
        let last = fs::read_to_string(self.suggested(&choices)).unwrap_or_default();
        let given = self.switches(&choices);
        for (key, value) in choices.rows(given.iter().map(|(k, v)| (k.as_str(), v.as_str()))) {
            // An answer edited in the file since then counts more than the game's.
            if ini_value(&last, key) == Some(value.as_str())
                && let Some(now) = ini_value(&text, key)
            {
                choices.follow(key, now);
            }
        }
        choices
    }

    /// The engine's environment.
    pub fn environment(&self, choices: &Choices) -> Vec<(String, OsString)> {
        let (w, h): Size = choices.size;
        let mut all: Vec<(String, OsString)> = vec![
            ("LARP_CACHE_DIR".into(), self.cache(choices).into()),
            ("LARP_DATA_DIR".into(), self.data(choices).into()),
            (
                "LARP_MNK_BINDINGS".into(),
                self.data(choices).join("bindings.ini").into(),
            ),
            ("LARP_FSR_PATH".into(), self.engine().join("fsr").into()),
            (
                "LARP_AMBIENT_LIVE".into(),
                self.engine().join("ambient-live.txt").into(),
            ),
            ("LARP_RESOLUTION".into(), format!("{w}x{h}").into()),
        ];
        for (name, value) in self.switches(choices) {
            // Those the engine's menu has a row for are in its settings file
            // instead ([`Self::suggest`]): a switch would lock the row.
            if choices.row(&name).is_none() {
                all.retain(|(n, _)| *n != name);
                all.push((name, value.into()));
            }
        }
        all
    }

    /// The baseline, the answers and the player's own lines, each switch once.
    fn switches(&self, choices: &Choices) -> Vec<(String, String)> {
        self.switches_for(
            choices,
            std::thread::available_parallelism().map_or(1, |n| n.get()),
            crate::system::ram_gib(),
        )
    }

    fn switches_for(&self, choices: &Choices, logical: usize, ram_gib: Option<u64>) -> Vec<(String, String)> {
        let fixed_workers = use_fixed_worker_switches(logical, ram_gib);
        let mut all: Vec<(String, String)> = Vec::new();
        let given = SWITCHES
            .into_iter()
            .filter(|(name, _)| fixed_workers || !FIXED_WORKER_SWITCHES.contains(name))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .chain(choices.switches().into_iter().map(|(k, v)| (k.to_owned(), v)))
            .chain(choices.extras.iter().cloned());
        for (name, value) in given {
            // A later one overrides an earlier one.
            all.retain(|(n, _)| *n != name);
            all.push((name, value));
        }
        all
    }

    /// The engine without a console window, and without switches that happen
    /// to be set on this PC.
    fn command(&self) -> Command {
        let mut command = Command::new(self.program());
        command
            .current_dir(self.engine())
            .env("NO_COLOR", "1")
            .creation_flags(CREATE_NO_WINDOW);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (name, _) in std::env::vars_os() {
            let own = name
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("LARP_");
            if own {
                command.env_remove(name);
            }
        }
        command
    }

    /// Prepares the title's shaders, all of them: minutes the first time, and
    /// what is there already is kept. The driver is given every one again, also
    /// those the engine remembers from before: that is when `d3d12.dll` converts
    /// the 3D models, which a new copy of the engine's folder does not have.
    pub fn prepare(&self, choices: &Choices) -> io::Result<Child> {
        let mut command = self.command();
        command.envs(self.environment(choices));
        command.env("LARP_PREPARE_FORCE_PIPELINES", "1").args([
            "prepare-shaders",
            "--console",
            "series-s",
            "--prepare-mode",
            "full",
        ]);
        command
            .arg(&choices.game)
            .stdout(Stdio::piped())
            .stderr(fs::File::create(self.preparation())?);
        command
            .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
            .spawn()
    }

    /// Starts the title. The log of the run before is kept beside the new one.
    pub fn play(&self, choices: &Choices) -> io::Result<Child> {
        let log = self.logs().join("last.log");
        if log.exists() {
            let _ = fs::rename(&log, self.logs().join("previous.log"));
        }
        let mut command = self.command();
        command
            .envs(self.environment(choices))
            .env("LARP_LOG_FILE", log)
            .stderr(fs::File::create(self.errors())?);
        command
            .arg("run")
            .arg(choices.game.join(GAME))
            .args(["--execute", "--console", "series-s"])
            .spawn()
    }

    /// Asks the engine to raise the NVIDIA driver's limit on shaders in the
    /// card's memory: 0 done, 2 it needs an administrator, 3 no such driver.
    pub fn driver_limit(&self) -> Option<i32> {
        self.command().arg("nvprofile").status().ok()?.code()
    }

    fn note(&self, choices: &Choices) -> PathBuf {
        self.cache(choices).join("prepared.txt")
    }

    /// What the prepared shaders belong to: this engine, this copy of the
    /// title, and this card with its driver. `None` if one of them cannot be
    /// read.
    pub fn prepared_for(&self, choices: &Choices, card: &str) -> Option<String> {
        let engine = self.engine();
        let mut key = String::new();
        for part in ["vodka.exe", "d3d12.dll", r"meshemu\tools\meshemu-conv.exe"] {
            key.push_str(&format!(
                "{:016x} ",
                fingerprint(&fs::read(engine.join(part)).ok()?)
            ));
        }
        for part in [GAME, SHADERS] {
            key.push_str(&format!(
                "{} ",
                fs::metadata(choices.game.join(part)).ok()?.len()
            ));
        }
        Some(key + card)
    }

    /// The converted 3D models lie beside the engine, so a new copy of it has
    /// none of them; newer cards need none.
    fn has_models(&self) -> bool {
        fs::read_dir(self.engine().join("meshemu").join("cache"))
            .is_ok_and(|files| files.flatten().any(|file| file.path().is_file()))
    }

    fn note_for(&self, key: &str) -> String {
        format!("{key}{}", if self.has_models() { MODELS } else { "" })
    }

    pub fn is_prepared(&self, choices: &Choices, key: Option<&str>) -> bool {
        let note = fs::read_to_string(self.note(choices));
        key.is_some_and(|key| note.is_ok_and(|note| note == self.note_for(key)))
    }

    /// Whether only the card or its driver is another one since the shaders
    /// were prepared: nothing is missing, but the driver compiles them again.
    /// Without converted models nobody knows if this card needs them.
    pub fn needs_only_the_driver(&self, choices: &Choices, key: Option<&str>) -> bool {
        // The engine's three parts and the title's two come first.
        let parts = |key: &str| key.splitn(6, ' ').take(5).collect::<String>();
        let note = fs::read_to_string(self.note(choices)).unwrap_or_default();
        note.ends_with(MODELS)
            && self.has_models()
            && key.is_some_and(|key| parts(&note) == parts(key))
    }

    pub fn note_prepared(&self, choices: &Choices, key: &str) -> io::Result<()> {
        fs::write(self.note(choices), self.note_for(key))
    }

    /// Whether a preparation was begun here before, so that part of the room
    /// it needs is taken already.
    pub fn has_begun(&self, choices: &Choices) -> bool {
        self.cache(choices).join("shaders").exists()
    }
}

/// 64-bit FNV-1a, eight bytes at a time: tells one build from another.
fn fingerprint(bytes: &[u8]) -> u64 {
    let step = |hash: u64, word: u64| (hash ^ word).wrapping_mul(0x0000_0100_0000_01b3);
    let mut words = bytes.chunks_exact(8);
    let hash = words.by_ref().fold(0xcbf2_9ce4_8422_2325, |h, w| {
        step(h, u64::from_le_bytes(w.try_into().expect("eight bytes")))
    });
    let rest = words
        .remainder()
        .iter()
        .fold(hash, |h, &b| step(h, u64::from(b)));
    step(rest, bytes.len() as u64)
}

/// The folder with the title's program for what was typed or picked: the
/// folder itself, or the program in it. In full, as the engine is started in
/// another folder.
pub fn game_folder(text: &str) -> PathBuf {
    let path = PathBuf::from(text.trim().trim_matches('"').trim());
    let path = std::path::absolute(&path).unwrap_or(path);
    let program = path
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(GAME));
    match path.parent() {
        Some(folder) if program => folder.to_owned(),
        _ => path,
    }
}

pub fn has_game(folder: &Path) -> bool {
    folder.join(GAME).is_file()
}

/// How far the preparation is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// Reading the title's files for shaders; how many files so far.
    Reading(u64),
    /// `.0` of `.1` shaders.
    Shaders(u64, u64),
}

/// The progress a line of the engine's output tells of.
pub fn progress(line: &str) -> Option<Progress> {
    if let Some(rest) = line.strip_prefix("PROGRESS ") {
        let (done, total) = rest.trim().split_once('/')?;
        return Some(Progress::Shaders(done.parse().ok()?, total.parse().ok()?));
    }
    let (_, rest) = line
        .strip_prefix("containers ")?
        .split_once("files scanned: ")?;
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    Some(Progress::Reading(rest[..digits].parse().ok()?))
}

/// Follows a preparation to its end: hands each progress to `each`, adds the
/// rest of the output to `log`, and returns the exit code.
pub fn follow(mut child: Child, log: &Path, mut each: impl FnMut(Progress)) -> io::Result<i32> {
    let mut kept = String::new();
    let mut lines = BufReader::new(child.stdout.take().expect("piped"));
    let mut line = Vec::new();
    while lines.read_until(b'\n', &mut line)? > 0 {
        let text = String::from_utf8_lossy(&line);
        match progress(text.trim_end()) {
            Some(p) => each(p),
            None => kept.push_str(&text),
        }
        line.clear();
    }
    let code = child.wait()?.code().unwrap_or(-1);
    if let Ok(mut log) = fs::OpenOptions::new().append(true).open(log) {
        let _ = write!(log, "\n{kept}\nexit code {code}\n");
    }
    Ok(code)
}

/// Why the engine gave up, in its own words; empty if it did not say. It ends
/// its error output with them.
pub fn reason(output: &Path) -> String {
    let output = fs::read(output).unwrap_or_default();
    let output = String::from_utf8_lossy(&output);
    let mut lines = output
        .lines()
        .skip_while(|line| !line.starts_with("Error: "));
    let first = lines.next().unwrap_or_default();
    // What it gives as the cause follows, set in by spaces.
    let more = lines.take_while(|line| line.is_empty() || line.starts_with(['C', ' ']));
    let text: Vec<_> = std::iter::once(first.trim_start_matches("Error: "))
        .chain(more)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(8)
        .collect();
    text.join("\n").chars().take(700).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::choices::QUESTIONS;
    use std::collections::HashMap;

    /// A folder for one test, gone after it.
    struct Temp(Folders);
    impl Temp {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("vice-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self(Folders { root })
        }
        fn file(&self, path: &str, text: &str) {
            let path = self.0.root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0.root);
        }
    }

    fn choices() -> Choices {
        Choices::suggested(Some(6.0), (1920, 1080))
    }

    #[test]
    fn each_switch_is_given_once_and_the_players_own_win() {
        let at = Folders {
            root: r"C:\BudgetVice".into(),
        };
        let mut c = choices();
        let plain = at.environment(&c);
        let map: HashMap<_, _> = plain.iter().cloned().collect();
        assert_eq!(map.len(), plain.len());
        assert_eq!(map["LARP_RESOLUTION"], "1664x936");
        // F10 has rows for these: they go into the engine's settings.
        for row in ["LARP_UPSCALER", "LARP_UPSCALER_SCALE", "LARP_FRAME_GENERATION", "LARP_FRAME_GENERATOR", "LARP_SHARPENING"] {
            assert!(!map.contains_key(row), "{row}");
        }
        assert_eq!(map["LARP_CACHE_DIR"], r"C:\BudgetVice\cache");
        assert_eq!(at.cache(&c), at.root.join("cache"));
        // The night answer overrides the baseline's skip list, once.
        assert_eq!(map["LARP_SKIP_PIPELINES"], "");
        assert!(!map.contains_key("LARP_TARGET_FPS"));
        // No target by default: the game keeps the player's settings.
        assert!(!map.contains_key("LARP_TARGET_SHOWN"));
        assert!(!map.contains_key("LARP_TARGET_FG"));
        let mut faster = c.clone();
        let night = QUESTIONS.iter().position(|q| q.key == "night").unwrap();
        let target = QUESTIONS.iter().position(|q| q.key == "target").unwrap();
        faster.answers[night] = 1;
        faster.answers[target] = 4; // 120 fps, frame generation Auto
        let faster: HashMap<_, _> = at.environment(&faster).into_iter().collect();
        // The target changes the scale and the multiplier, so they stay fixed.
        assert_eq!(faster.len(), map.len() + 4);
        assert_eq!(faster["LARP_FRAME_GENERATION"], "2x");
        assert_eq!(faster["LARP_UPSCALER_SCALE"], "0.8");
        assert_eq!(faster["LARP_SKIP_PIPELINES"], "f22a76fcb967ee59,b58eb3ca6ee46427,f607780aa8e502d0");
        assert_eq!(faster["LARP_TARGET_SHOWN"], "120");
        assert_eq!(faster["LARP_TARGET_FG"], "auto");
        c.extras = vec![
            ("LARP_FRAME_RATE".into(), "120".into()),
            ("LARP_NEW".into(), "1".into()),
        ];
        let own: HashMap<_, _> = at.environment(&c).into_iter().collect();
        assert_eq!(
            (own.len(), &own["LARP_FRAME_RATE"]),
            (map.len() + 1, &OsString::from("120"))
        );
        // A cache moved elsewhere has its own note of what is ready in it.
        c.extras = vec![("LARP_CACHE_DIR".into(), r"E:\cache".into())];
        assert_eq!(at.note(&c), Path::new(r"E:\cache\prepared.txt"));
        c.extras[0].1 = r"..\moved".into();
        assert_eq!(at.cache(&c), at.engine().join(r"..\moved"));
    }

    #[test]
    fn the_first_start_makes_the_settings_and_later_ones_leave_them() {
        let t = Temp::new("first");
        t.0.make(&choices()).unwrap();
        let settings = t.0.settings(&choices());
        let first = fs::read_to_string(&settings).unwrap();
        for line in FIRST_SETTINGS.lines() {
            assert!(first.contains(line), "{line}");
        }
        for (key, value) in [
            ("upscaler", "fsr"),
            ("upscaler_mode", "0.8"),
            ("frame_generation", "2x"),
            ("frame_generator", "mvfg"),
            ("upscaler_sharpening", "off"),
        ] {
            assert_eq!(ini_value(&first, key), Some(value), "{key}");
        }
        let changed = first.replace("motion_blur = off", "motion_blur = on");
        fs::write(&settings, &changed).unwrap();
        t.0.make(&choices()).unwrap();
        assert_eq!(fs::read_to_string(&settings).unwrap(), changed);
    }

    #[test]
    fn a_change_in_the_game_stays_until_the_launcher_gets_another_answer() {
        let t = Temp::new("rows");
        let mut c = choices();
        t.0.make(&c).unwrap();
        let settings = t.0.settings(&c);
        let row = |key: &str| ini_value(&fs::read_to_string(&settings).unwrap(), key).map(str::to_owned);
        let pick = |key: &str, value: &str| {
            let text = fs::read_to_string(&settings).unwrap();
            fs::write(&settings, ini_with(&text, ROWS_IN, key, value)).unwrap();
        };
        pick("upscaler_mode", "0.45"); // no answer of the launcher's
        pick("frame_generation", "off");
        c = t.0.followed(c);
        let frames = QUESTIONS.iter().position(|q| q.key == "frames").unwrap();
        assert_eq!((c.answers[0], c.answers[frames]), (1, 0));
        t.0.make(&c).unwrap();
        assert_eq!(row("upscaler_mode").as_deref(), Some("0.45"));
        assert_eq!(row("frame_generation").as_deref(), Some("off"));
        c.answers[0] = 4;
        t.0.make(&c).unwrap();
        assert_eq!(row("upscaler_mode").as_deref(), Some("performance"));
        // A switch of the player's own is fixed, and the file keeps its value.
        c.extras = vec![("LARP_UPSCALER_SCALE".into(), "0.4".into())];
        t.0.make(&c).unwrap();
        assert_eq!(row("upscaler_mode").as_deref(), Some("performance"));
        assert!(t.0.environment(&c).contains(&("LARP_UPSCALER_SCALE".into(), "0.4".into())));
    }

    #[test]
    fn a_line_of_an_ini_file_is_replaced_or_added_in_its_section() {
        let set = |text: &str| ini_with(text, "[picture]", "upscaler", "fsr");
        assert_eq!(set("[picture]\nupscaler = off\n[x]\n"), "[picture]\nupscaler = fsr\n[x]\n");
        assert_eq!(set("[a]\r\nb = 1\r\n[picture]\r\nc = 2\r\n"), "[a]\r\nb = 1\r\n[picture]\r\nupscaler = fsr\r\nc = 2\r\n");
        assert_eq!(set("[a]\nb = 1\n"), "[a]\nb = 1\n[picture]\nupscaler = fsr\n");
        assert_eq!(set(""), "[picture]\r\nupscaler = fsr\r\n");
        assert_eq!(ini_value("upscaler_mode = a\nupscaler=b\n upscaler = c", "upscaler"), Some("c"));
    }

    #[test]
    fn a_part_that_is_not_there_is_named() {
        let t = Temp::new("parts");
        assert_eq!(t.0.missing().len(), PARTS.len() + 1);
        for part in PARTS {
            t.file(&format!(r"engine\{part}"), "x");
        }
        assert_eq!(t.0.missing(), ["shader-replace"]);
        t.file(r"engine\shader-replace\a.dxil", "x");
        assert!(t.0.missing().is_empty());
    }

    #[test]
    fn shaders_are_prepared_again_for_another_engine_title_or_card() {
        let t = Temp::new("prepared");
        for part in ["vodka.exe", "d3d12.dll", r"meshemu\tools\meshemu-conv.exe"] {
            t.file(&format!(r"engine\{part}"), "one");
        }
        t.file(&format!(r"game\{GAME}"), "title");
        let mut c = choices();
        c.game = t.0.root.join("game");
        assert_eq!(t.0.prepared_for(&c, "card"), None);
        t.file(r"game\shaders.rpf", "shaders");
        let key = t.0.prepared_for(&c, "card").unwrap();
        t.0.make(&c).unwrap();
        let ready = |key: Option<&str>| t.0.is_prepared(&c, key);
        let driver = |key: Option<&str>| t.0.needs_only_the_driver(&c, key);
        assert!(!ready(Some(&key)));
        // A card that draws the 3D models itself: none are converted.
        t.0.note_prepared(&c, &key).unwrap();
        assert!(ready(Some(&key)) && !ready(None));
        let other = t.0.prepared_for(&c, "other card with a driver");
        assert!(!ready(other.as_deref()) && !driver(other.as_deref()));
        t.file(r"engine\meshemu\cache\a.dxil", "x");
        t.0.note_prepared(&c, &key).unwrap();
        assert!(ready(Some(&key)));
        assert!(!ready(other.as_deref()) && driver(other.as_deref()));
        // A new copy of the engine's folder.
        fs::remove_file(t.0.engine().join(r"meshemu\cache\a.dxil")).unwrap();
        fs::create_dir(t.0.engine().join(r"meshemu\cache\folder")).unwrap();
        assert!(!ready(Some(&key)) && !driver(Some(&key)));
        t.file(r"engine\meshemu\cache\a.dxil", "x");
        assert!(ready(Some(&key)));
        t.file(r"engine\vodka.exe", "two");
        let newer = t.0.prepared_for(&c, "card");
        assert!(!ready(newer.as_deref()) && !driver(newer.as_deref()));
    }

    #[test]
    fn the_engines_output_is_understood() {
        assert_eq!(
            progress("PROGRESS 64/25985"),
            Some(Progress::Shaders(64, 25985))
        );
        let reading = "containers   scanning for shaders (files scanned: 32, unique shaders: 29, processed: 29)";
        assert_eq!(progress(reading), Some(Progress::Reading(32)));
        for other in [
            "",
            "PROGRESS",
            "PROGRESS x/y",
            "containers   scanning for shaders",
            "canaries     0 checked",
        ] {
            assert_eq!(progress(other), None, "{other}");
        }
    }

    #[test]
    fn a_folder_or_the_program_in_it_names_the_title() {
        for text in [
            r"D:\Games\X",
            r#" "D:\Games\X" "#,
            r"D:\Games\X\game_scarlett_master.exe",
            r"D:\Games\X\GAME_Scarlett_master.EXE",
        ] {
            assert_eq!(game_folder(text), PathBuf::from(r"D:\Games\X"), "{text}");
        }
        assert!(!has_game(Path::new("")) && !has_game(Path::new(r"C:\Windows")));
        assert_eq!(game_folder(" "), PathBuf::new());
        assert!(game_folder(r"..\X").is_absolute());
    }

    #[test]
    fn the_engine_says_why_it_gave_up() {
        let t = Temp::new("reason");
        let said = |text: &str| {
            t.file("out.log", text);
            reason(&t.0.root.join("out.log"))
        };
        let log = "2026-12-24T08:00:00Z  INFO larp: vodka build\n";
        assert_eq!(said(log), "");
        assert_eq!(said(&format!("{log}Error: no card\n")), "no card");
        let long =
            "Error: cannot read x\n\nCaused by:\n    0: opening it\n    1: Access is denied.\n";
        assert_eq!(
            said(&format!("{log}{long}{log}")),
            "cannot read x\nCaused by:\n0: opening it\n1: Access is denied."
        );
        assert_eq!(reason(Path::new(r"C:\not\there.log")), "");
    }

    #[test]
    fn builds_are_told_apart() {
        let long = vec![7u8; 4099];
        let mut other = long.clone();
        other[4098] = 8;
        assert_ne!(fingerprint(&long), fingerprint(&other));
        assert_ne!(fingerprint(b""), fingerprint(b"\0"));
        assert_ne!(fingerprint(&[0; 8]), fingerprint(&[0; 16]));
    }

    #[test]
    fn high_core_memory_pcs_use_the_engines_worker_scaling() {
        let at = Folders {
            root: r"C:\BudgetVice".into(),
        };
        let c = choices();
        let fixed = |logical: usize, ram: Option<u64>| -> HashMap<String, String> {
            at.switches_for(&c, logical, ram).into_iter().collect()
        };
        for (logical, ram) in [(8, Some(4)), (15, Some(64)), (32, Some(31)), (16, None)] {
            let map = fixed(logical, ram);
            assert_eq!(map["LARP_PIPELINE_WORKERS"], "4");
            assert_eq!(map["LARP_PRELOAD_THREADS"], "4");
            assert_eq!(map["LARP_IN_WORLD_PIPELINE_WORKERS"], "2");
        }
        for (logical, ram) in [(16, 32), (32, 32), (24, 64), (32, 256)] {
            let map = fixed(logical, Some(ram));
            for key in FIXED_WORKER_SWITCHES {
                assert!(!map.contains_key(key), "{logical}/{ram} kept {key}");
            }
        }
        // A player's own line still wins on a big PC.
        let mut own = choices();
        own.extras = vec![("LARP_PIPELINE_WORKERS".into(), "24".into())];
        let map: HashMap<_, _> = at.switches_for(&own, 32, Some(256)).into_iter().collect();
        assert_eq!(map["LARP_PIPELINE_WORKERS"], "24");
    }

    #[test]
    fn use_fixed_worker_switches_needs_both_many_threads_and_ram() {
        assert!(use_fixed_worker_switches(15, Some(256)));
        assert!(use_fixed_worker_switches(32, Some(31)));
        assert!(use_fixed_worker_switches(16, None));
        assert!(!use_fixed_worker_switches(16, Some(32)));
        assert!(!use_fixed_worker_switches(32, Some(256)));
    }
}
