//! The speech model, through the library of sherpa-onnx. It is loaded by the process that recognizes, and only there.
use crate::{
    engine::{BLOCK, Model, RATE, Token},
    ffi::*,
};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    mem::zeroed,
    path::Path,
};

/// The structures in ffi.rs belong to this version
const VERSION: &str = "2.0.4";

type Recognizer = SherpaOnnxOfflineRecognizer;
type Stream = SherpaOnnxOfflineStream;
type Vad = SherpaOnnxVoiceActivityDetector;

struct Library {
    decode: unsafe extern "C" fn(*const Recognizer, *const Stream),
    stream: unsafe extern "C" fn(*const Recognizer) -> *const Stream,
    end_stream: unsafe extern "C" fn(*const Stream),
    accept: unsafe extern "C" fn(*const Stream, i32, *const f32, i32),
    result: unsafe extern "C" fn(*const Stream) -> *const SherpaOnnxOfflineRecognizerResult,
    end_result: unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerResult),
    listen: unsafe extern "C" fn(*const Vad, *const f32, i32),
    detected: unsafe extern "C" fn(*const Vad) -> i32,
    clear: unsafe extern "C" fn(*const Vad),
}

pub struct Sherpa {
    library: Library,
    recognizer: *const Recognizer,
    vad: *const Vad,
    blocks: usize,
}

fn open(path: &Path) -> Result<*mut c_void, String> {
    let name = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: a valid string. The library is trusted: it belongs to root.
    let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
    if handle.is_null() { Err(format!("cannot load {}", path.display())) } else { Ok(handle) }
}

/// # Safety
/// `F` has to be the type of the function with this name.
unsafe fn symbol<F: Copy>(library: *mut c_void, name: &str) -> Result<F, String> {
    const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
    let c = CString::new(format!("SherpaOnnx{name}")).map_err(|e| e.to_string())?;
    // SAFETY: the handle comes from dlopen
    let address = unsafe { libc::dlsym(library, c.as_ptr()) };
    if address.is_null() {
        return Err(format!("{name} is missing in the library"));
    }
    // SAFETY: the same size, and the caller answers for the type
    Ok(unsafe { std::mem::transmute_copy(&address) })
}

impl Sherpa {
    /// `root` holds the library and the models
    pub fn load(root: &Path, model: &str, threads: i32) -> Result<Self, String> {
        let dir = root.join(model);
        let file = |name: &str| {
            let path = dir.join(name);
            if !path.exists() {
                return Err(format!("{} is missing", path.display()));
            }
            CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())
        };
        let (encoder, decoder, joiner) = (file("encoder.int8.onnx")?, file("decoder.int8.onnx")?, file("joiner.int8.onnx")?);
        let (tokens, silero) = (file("tokens.txt")?, file("../silero_vad.onnx")?);
        open(&root.join("lib/libonnxruntime.so"))?;
        let so = open(&root.join("lib/libsherpa-onnx-c-api.so"))?;
        // SAFETY: the types are those of the header of VERSION, which is checked first
        unsafe {
            let version = symbol::<unsafe extern "C" fn() -> *const c_char>(so, "GetVersionStr")?();
            let version = CStr::from_ptr(version).to_string_lossy();
            if version != VERSION {
                return Err(format!("sherpa-onnx is {version} and not {VERSION}"));
            }
            let library = Library {
                decode: symbol(so, "DecodeOfflineStream")?,
                stream: symbol(so, "CreateOfflineStream")?,
                end_stream: symbol(so, "DestroyOfflineStream")?,
                accept: symbol(so, "AcceptWaveformOffline")?,
                result: symbol(so, "GetOfflineStreamResult")?,
                end_result: symbol(so, "DestroyOfflineRecognizerResult")?,
                listen: symbol(so, "VoiceActivityDetectorAcceptWaveform")?,
                detected: symbol(so, "VoiceActivityDetectorDetected")?,
                clear: symbol(so, "VoiceActivityDetectorClear")?,
            };
            // All zero means the defaults of the library, as in its own examples
            let mut config: SherpaOnnxVadModelConfig = zeroed();
            config.silero_vad.model = silero.as_ptr();
            // Rather too much than too little: what is taken for silence is not recognized
            config.silero_vad.threshold = 0.3;
            config.silero_vad.min_silence_duration = 0.1;
            config.silero_vad.min_speech_duration = 0.06;
            config.silero_vad.max_speech_duration = 10.0;
            config.silero_vad.window_size = BLOCK as i32;
            config.sample_rate = RATE as i32;
            config.num_threads = 1;
            config.provider = c"cpu".as_ptr();
            let create: unsafe extern "C" fn(*const SherpaOnnxVadModelConfig, f32) -> *const Vad =
                symbol(so, "CreateVoiceActivityDetector")?;
            let vad = create(&config, 30.0);

            let mut config: SherpaOnnxOfflineRecognizerConfig = zeroed();
            config.feat_config.sample_rate = RATE as i32;
            config.feat_config.feature_dim = 80;
            config.model_config.transducer.encoder = encoder.as_ptr();
            config.model_config.transducer.decoder = decoder.as_ptr();
            config.model_config.transducer.joiner = joiner.as_ptr();
            config.model_config.tokens = tokens.as_ptr();
            config.model_config.num_threads = threads;
            config.model_config.provider = c"cpu".as_ptr();
            config.model_config.model_type = c"nemo_transducer".as_ptr();
            config.decoding_method = c"greedy_search".as_ptr();
            let create: unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerConfig) -> *const Recognizer =
                symbol(so, "CreateOfflineRecognizer")?;
            let recognizer = create(&config);
            if vad.is_null() || recognizer.is_null() {
                return Err(format!("cannot load the model in {}", dir.display()));
            }
            Ok(Self { library, recognizer, vad, blocks: 0 })
        }
    }
}

impl Model for Sherpa {
    fn recognize(&mut self, sound: &[f32]) -> Vec<Token> {
        let library = &self.library;
        // SAFETY: the pointers come from the library and are given back once. The result is copied before.
        unsafe {
            let stream = (library.stream)(self.recognizer);
            (library.accept)(stream, RATE as i32, sound.as_ptr(), sound.len() as i32);
            (library.decode)(self.recognizer, stream);
            let result = (library.result)(stream);
            let mut tokens = Vec::new();
            if let Some(result) = result.as_ref()
                && !result.timestamps.is_null()
                && !result.tokens_arr.is_null()
            {
                for index in 0..result.count.max(0) as usize {
                    tokens.push(Token {
                        text: CStr::from_ptr(*result.tokens_arr.add(index)).to_string_lossy().into_owned(),
                        start: *result.timestamps.add(index),
                    });
                }
            }
            (library.end_result)(result);
            (library.end_stream)(stream);
            tokens
        }
    }

    fn is_speech(&mut self, block: &[f32]) -> bool {
        // SAFETY: a valid block and detector
        unsafe {
            (self.library.listen)(self.vad, block.as_ptr(), block.len() as i32);
            // It collects the sound of what it takes for a sentence, which is not needed
            self.blocks += 1;
            if self.blocks.is_multiple_of(32) {
                (self.library.clear)(self.vad);
            }
            (self.library.detected)(self.vad) != 0
        }
    }
}
