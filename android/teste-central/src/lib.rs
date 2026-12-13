//! Teste do DJ OS na central multimídia (Android 11 de 32 bits, RK3326).
//!
//! Responde três perguntas antes de portar o DJ OS inteiro:
//! 1. a tela: o egui desenha rápido o bastante na Mali-G31 (FPS com waveform rolando)?
//! 2. o som: o Android deixa um app abrir os 4 canais da REV1 (master 1-2, fone 3-4)?
//! 3. o motor: o motor de áudio do DJ OS (o mesmo código de `src/engine/`) dá conta tocando de
//!    verdade, com efeitos e keylock, sem estalar?
//!
//! O motor e o `shared.rs` são os arquivos do projeto (#[path]), sem cópia.
#![allow(dead_code)]

pub use dj_os_analise::{loudness, track};

#[path = "../../../src/shared.rs"]
pub mod shared;
#[path = "../../../src/engine/mod.rs"]
pub mod engine;

/// Só o cabeçalho de WAV (o record.rs de verdade depende da tela e da biblioteca do PC).
pub mod record {
    pub fn wav_header(rate: u32, data_bytes: u32) -> [u8; 44] {
        let mut h = [0u8; 44];
        let mut put = |at: usize, b: &[u8]| h[at..at + b.len()].copy_from_slice(b);
        put(0, b"RIFF");
        put(4, &(36 + data_bytes).to_le_bytes());
        put(8, b"WAVEfmt ");
        put(16, &16u32.to_le_bytes());
        put(20, &1u16.to_le_bytes());
        put(22, &2u16.to_le_bytes());
        put(24, &rate.to_le_bytes());
        put(28, &(rate * 4).to_le_bytes());
        put(32, &4u16.to_le_bytes());
        put(34, &16u16.to_le_bytes());
        put(36, b"data");
        put(40, &data_bytes.to_le_bytes());
        h
    }
}

mod app;
#[cfg(target_os = "android")]
mod usb_midi;
#[cfg(target_os = "android")]
mod usb_audio;

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(android: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("djos-teste"));
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(move |b| {
            b.with_android_app(android);
        })),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native("DJ OS teste", options, Box::new(|cc| Ok(Box::new(app::Teste::new(cc))))) {
        log::error!("eframe: {e}");
    }
}
