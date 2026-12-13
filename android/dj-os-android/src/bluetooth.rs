//! Caixa Bluetooth: no DJ OS do Linux é BlueZ + PipeWire. Na versão Android ainda não existe;
//! ficam os nomes que o resto do programa usa (o modo aparece em CONFIG, mas não liga nada).

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BtMode {
    #[default]
    Off,
    Master,
    Retorno,
}

impl BtMode {
    pub fn name(self) -> &'static str {
        match self {
            BtMode::Off => "DESLIGADO",
            BtMode::Master => "MASTER",
            BtMode::Retorno => "RETORNO",
        }
    }

    pub fn next(self) -> BtMode {
        match self {
            BtMode::Off => BtMode::Master,
            BtMode::Master => BtMode::Retorno,
            BtMode::Retorno => BtMode::Off,
        }
    }
}

const SEM: &str = "Bluetooth ainda não existe na versão Android";

pub fn hold_on(_secs: u64) -> Result<(), String> {
    Err(SEM.into())
}

pub fn ensure_on() -> Result<(), String> {
    Err(SEM.into())
}
