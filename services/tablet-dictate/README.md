# tablet-dictate: voice typing of any length

Speech becomes text on the tablet itself; nothing leaves it. The on-screen keyboard uses it, and so does the entry "Voice typing"
in the menu. It replaces a shell script that recorded first and recognized afterwards. That script stopped at 110 to 120 s, and
typed nothing at all for more than about 20 s of speech: the recognizer prints its result in blocks of 4096 bytes, other output came
between them, and the JSON could not be read any more.

    tablet-dictate                 start to record, or stop and type the text
    tablet-dictate start           record until the next command
    tablet-dictate stop            print the text
    tablet-dictate cancel          forget it
    tablet-dictate --file F [--times]     text of a WAV file (one channel, 16 bits, 16 kHz)
    tablet-dictate microphone [headset|built-in|switch]     whether a headset's microphone may be used
    tablet-dictate talk [--left]   for the keyboard: lines on standard input and output, see src/client.rs and src/daemon.rs

## How it works

One program with several processes, so that the small one that records does not depend on the large one with the model:

- `pw-record` takes the sound with a real-time priority and writes it into a pipe that holds 32 s.
- `serve`, a small service, starts with the first connection (`system/tablet-dictate.socket`). It writes the sound into the private
  runtime folder, which is in memory, in files of 10 s, and deletes each file once its text is there.
- `worker` holds the model. It is started together with the recording and ends three minutes after the last dictation, which gives
  the memory back. If it is killed, the next one goes on after the last finished piece.
- `talk` stands between the keyboard and the service and connects again when the service crashed. Sound and text are in the folder, so
  the dictation goes on.

`src/engine.rs` cuts the sound. Silero VAD finds the speech. The model always gets the last sentences together, up to 14 s, and a
sentence is final only when the next one has clearly begun, so the model itself sets punctuation and capitals across a pause to think.
For somebody who does not pause it cuts in the longest gap between two words and gives the three words before it to the next piece as
overlap. Without speech there is nothing to recognize.

If the keyboard goes away, the recording stops and the text waits for the next one. Ten minutes without speech end a forgotten recording.

## Media and headsets

`src/media.rs` pauses the media players before the microphone opens, and lets them go on afterwards. It pauses only programs that play
sound on this tablet, so a TV or a remote speaker goes on, and it leaves programs alone that also record, which are in a call. Players
that somebody has touched meanwhile stay as they are, and so do all if the sound would come out somewhere else than before, for example
after a headset was disconnected. The names of the players are in the runtime folder, so they also go on after a crash. A sound without
the MPRIS interface cannot be paused.

A headset's microphone is used when one is connected (`src/audio.rs`): devices that BlueZ calls headset, headphone or hands-free, not
loudspeakers and cars, and only with a codec of 16 kHz (mSBC, LC3). With the 8 kHz of CVSD more words were wrong. The profile of the
headset is not changed here: recording from its source makes WirePlumber change it, and WirePlumber changes it back two seconds after
the end, also after a crash. During somebody else's recording it is left alone. The built-in microphone records from the first moment,
and goes on beside the headset's; `src/capture.rs` changes over in a pause and comes back, without a gap, if the headset fails. The
entry "Voice typing microphone" in the menu changes between "headset" and "built-in"; `~/.config/tablet-dictate/microphone` holds it.

## Priority

`system/tablet-dictate.service` gives processor weight 900, between the desktop (1000) and the application in front (800), and the best
protection against a lack of memory that a user's service may have. The process with the model asks for a fast core while it works
(uclamp 640 of 1024). Only `pw-record` has a real-time priority, below PipeWire's; the kernel ends it if it keeps a core for 0.5 s. All of it belongs to
these processes, so it is over when they end.

## Files that are not from here

| File | From | Licence | SHA-256 |
|---|---|---|---|
| `silero_vad.onnx` | https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx | MIT | 9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6 |

`src/ffi.rs` is made from `sherpa-onnx/c-api/c-api.h` of sherpa-onnx 2.0.4 with bindgen:

    bindgen c-api.h --no-doc-comments --no-layout-tests --rust-target 1.85 --rust-edition 2024 --allowlist-function none -o ffi.rs --allowlist-type \
      "SherpaOnnxOfflineRecognizerConfig|SherpaOnnxOfflineRecognizerResult|SherpaOnnxOfflineRecognizer|SherpaOnnxOfflineStream|SherpaOnnxVadModelConfig|SherpaOnnxVoiceActivityDetector"

The program refuses any other version of the library, because the structures change between versions.

## Build, test, install

`scripts/build-rust.sh tablet-dictate` builds it, `cargo test` in this folder runs the unit tests, and `test/service.py` tests the service
with a stand-in for the recorder. The eyahOS image contains the program and its service, but neither the library nor a model. They go to
`/opt/parakeet`, owned by root:

    /opt/parakeet/lib/libonnxruntime.so, libsherpa-onnx-c-api.so    from the shared arm64 build of sherpa-onnx 2.0.4
    /opt/parakeet/silero_vad.onnx                                   see above
    /opt/parakeet/small/{encoder,decoder,joiner}.int8.onnx, tokens.txt    a Parakeet (NeMo transducer) model
