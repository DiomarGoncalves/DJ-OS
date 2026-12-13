//! Firmware do aparelho: no Linux o DJ OS se atualiza por pendrive (`.djos` assinado). Na versão
//! Android a atualização é o próprio APK; ficam os nomes que a tela de configuração usa.
use crate::app::SharedApp;
use std::path::PathBuf;

#[derive(Default)]
pub struct FwState {
    /// "Versão X · instalado…" ou "modo de teste".
    pub info: String,
    /// Arquivos de firmware achados nos pendrives.
    pub files: Vec<PathBuf>,
    /// Andamento/resultado da última ação.
    pub msg: String,
    pub busy: bool,
}

pub fn refresh_info(shared: &SharedApp) {
    shared.lock().fw.info = format!("DJ OS Android {}", env!("CARGO_PKG_VERSION"));
}

pub fn search(shared: &SharedApp) {
    shared.lock().fw.msg = "no Android a atualização é pelo APK".into();
}

pub fn install(shared: &SharedApp, _file: PathBuf) {
    search(shared);
}

/// "desligar"/"reiniciar": no Android fecha o app (a central continua ligada).
pub fn power(_shared: &SharedApp, _what: &'static str) {
    std::process::exit(0);
}
