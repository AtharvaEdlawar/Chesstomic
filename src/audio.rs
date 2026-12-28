use rodio::{Decoder, OutputStream, Sink};
use std::{
    io::Cursor,
    sync::{OnceLock, mpsc},
    thread,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundEvent {
    Move,
    Castle,
    Check,
    Capture,
    Checkmate,
    Promotion,
}

pub fn play(event: SoundEvent) {
    static PLAYER: OnceLock<Option<mpsc::Sender<&'static [u8]>>> = OnceLock::new();
    let player = PLAYER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<&'static [u8]>();
        thread::Builder::new()
            .name("chesstomic-audio".into())
            .spawn(move || {
                let (_stream, stream_handle) = match OutputStream::try_default() {
                    Ok(output) => output,
                    Err(error) => {
                        eprintln!("Could not open the audio output: {error}");
                        return;
                    }
                };
                while let Ok(bytes) = receiver.recv() {
                    let source = match Decoder::new(Cursor::new(bytes)) {
                        Ok(source) => source,
                        Err(error) => {
                            eprintln!("Could not decode a ChessTomic sound: {error}");
                            continue;
                        }
                    };
                    match Sink::try_new(&stream_handle) {
                        Ok(sink) => {
                            sink.append(source);
                            sink.detach();
                        }
                        Err(error) => eprintln!("Could not play a ChessTomic sound: {error}"),
                    }
                }
            })
            .map(|_| sender)
            .map_err(|error| eprintln!("Could not start ChessTomic audio: {error}"))
            .ok()
    });
    let Some(player) = player else {
        return;
    };
    let bytes: &'static [u8] = match event {
        SoundEvent::Move => include_bytes!("../assets/sounds/move.ogg"),
        SoundEvent::Castle => include_bytes!("../assets/sounds/castle.ogg"),
        SoundEvent::Check => include_bytes!("../assets/sounds/check.ogg"),
        SoundEvent::Capture => include_bytes!("../assets/sounds/capture.ogg"),
        SoundEvent::Checkmate => include_bytes!("../assets/sounds/checkmate.ogg"),
        SoundEvent::Promotion => include_bytes!("../assets/sounds/promote.ogg"),
    };
    let _ = player.send(bytes);
}
