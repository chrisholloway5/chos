//! Gets the GPU half of this program ready for the card.
//!
//! It is stored as text that the graphics driver can translate by itself. But the driver sees
//! it as one piece, which takes a minute for seven programs and five for thirty. NVIDIA's
//! own tools can do one function at a time, in seconds. So `desktop warm-up` uses them once
//! for each new build, and keeps the result next to this program.

use std::error::Error;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use cuda_core::artifacts::ArtifactPayloadKind::Ptx;
use cuda_core::{CudaContext, sys};

use crate::kernels::kernels;

type Answer<T> = Result<T, Box<dyn Error>>;

/// In front of the result: what it was made from, and what it must be.
const HEAD: usize = 16;

/// Loads the result of the last [`prepare`] if it belongs to this program. If not, the driver
/// does the work, and remembers it too.
pub fn load(context: &Arc<CudaContext>) -> Answer<kernels::LoadedModule> {
    let kept = fs::read(place()?).unwrap_or_default();
    if kept.len() > HEAD {
        let (head, code) = kept.split_at(HEAD);
        if head == marks(&text()?, code) {
            // SAFETY: the mark says that this is all of what the tools made.
            let module = unsafe { context.load_module_from_bytes(code)? };
            return Ok(kernels::from_module(module)?);
        }
    }
    Ok(kernels::load(context)?)
}

/// Translates the program for this card.
pub fn prepare() -> Answer<()> {
    let context = CudaContext::new(0)?;
    let text = text()?;
    let folder = std::env::temp_dir().join(format!("chos-desktop-{}", std::process::id()));
    fs::create_dir_all(&folder)?;
    let made = translate(&folder, &text, &card(&context)?);
    fs::remove_dir_all(&folder)?;
    let code = made?;
    let place = place()?;
    let new = place.with_extension("new");
    fs::write(&new, [&marks(&text, &code)[..], &code].concat())?;
    // All at once, so that nobody ever reads half of it.
    Ok(fs::rename(new, place)?)
}

fn translate(folder: &Path, text: &[u8], card: &str) -> Answer<Vec<u8>> {
    let [from, parts, to] = ["desktop.ptx", "desktop.o", "desktop.cubin"].map(|f| folder.join(f));
    fs::write(&from, text)?;
    let mut steps = [Command::new("ptxas"), Command::new("nvlink")];
    // `-c` is what makes it one function at a time, here on four threads.
    steps[0].args(["-c", "-split-compile", "4"]).arg(&from).arg("-o").arg(&parts);
    steps[1].arg(&parts).arg("-o").arg(&to);
    for step in &mut steps {
        if !step.arg(card).status()?.success() {
            return Err("NVIDIA's tools did not accept the GPU program".into());
        }
    }
    Ok(fs::read(to)?)
}

fn place() -> Answer<PathBuf> {
    Ok(std::env::current_exe()?.with_extension("cubin"))
}

/// The GPU program as text.
fn text() -> Answer<Vec<u8>> {
    let modules = cuda_core::embedded::embedded_modules_from_current_exe()?;
    let text = modules.iter().find_map(|module| module.payload(Ptx));
    Ok(text.ok_or("there is no GPU program in this file")?.to_vec())
}

fn marks(text: &[u8], code: &[u8]) -> [u8; HEAD] {
    let mark = |bytes: &[u8]| {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        hasher.finish().to_le_bytes()
    };
    let mut both = [0; HEAD];
    both[..8].copy_from_slice(&mark(text));
    both[8..].copy_from_slice(&mark(code));
    both
}

/// What the tools call this kind of card, such as `-arch=sm_120`.
fn card(context: &CudaContext) -> Answer<String> {
    let ask = |what| {
        let mut value = 0;
        // SAFETY: `value` is a valid place for the answer.
        let failed = unsafe { sys::cuDeviceGetAttribute(&mut value, what, context.cu_device()) };
        if failed == 0 { Ok(value) } else { Err("the card does not say what it is") }
    };
    let major = ask(sys::CUdevice_attribute_enum_CU_DEVICE_ATTRIBUTE_COMPUTE_CAPABILITY_MAJOR)?;
    let minor = ask(sys::CUdevice_attribute_enum_CU_DEVICE_ATTRIBUTE_COMPUTE_CAPABILITY_MINOR)?;
    Ok(format!("-arch=sm_{major}{minor}"))
}
