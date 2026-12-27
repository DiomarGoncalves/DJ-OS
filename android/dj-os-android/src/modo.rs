//! Modo da central (CONFIG → SISTEMA): DJ ou MULTIMÍDIA.
//!
//! DJ: a central liga direto no DJ OS (ele vira a tela inicial do Android) e os apps da iMotor,
//! do Google, navegadores e GPS ficam desativados (`pm disable-user`: continuam instalados, só não
//! rodam nem aparecem). MULTIMÍDIA: reativa a mesma lista e devolve a tela inicial do Android.
//! A troca roda como root pelo serviço `messi` da iMotor, como o ajudante do celular (src/phone.rs).
//! O estado fica em `/data/local/tmp/djos-modo/estado` (o log da última troca, ao lado).

/// Desativados no modo DJ. Fica tudo que o som, o Bluetooth, o Wi-Fi, o ventilador, o volante e a
/// instalação do DJ OS precisam. O DJ OS tem teclado próprio; o Gboard sai porque, sem o Google, abre
/// a tela "ative o Google Play Services" por cima do DJ OS a cada boot. Fica o teclado AOSP (pinyin).
pub const DESATIVAR: &[&str] = &[
    // apps da iMotor e do carro
    "com.imotor.aux", "com.imotor.avin", "com.imotor.backcar", "com.imotor.bootguide", "com.imotor.disclaimer",
    "com.imotor.dreams.basic", "com.imotor.filemanager", "com.imotor.fmam", "com.imotor.help", "com.imotor.music",
    "com.imotor.navigation", "com.imotor.phoneconnect", "com.imotor.video", "com.imotor.launcher3",
    "com.txznet.viper", "com.carletter.car", "com.clw.vehicleinfos",
    // GPS, navegador e outros
    "com.nng.igo.primong.igoworld", "com.waze", "ru.yandex.yandexnavi", "com.android.chrome", "com.adobe.reader",
    "com.hiqrecorder.full", "com.android.gallery3d", "com.android.soundrecorder",
    "com.android.providers.partnerbookmarks",
    // Google (o instalador de apps fica)
    "com.google.android.inputmethod.latin", "com.android.vending", "com.google.android.gms", "com.google.android.gsf", "com.google.android.gms.location.history",
    "com.google.android.apps.maps", "com.google.android.youtube", "com.google.android.apps.restore",
    "com.google.android.configupdater", "com.google.android.feedback", "com.google.android.onetimeinitializer",
    "com.google.android.partnersetup", "com.google.android.syncadapters.calendar",
    "com.google.android.syncadapters.contacts", "com.google.android.tts",
];

pub const ESTADO: &str = "/data/local/tmp/djos-modo/estado";

/// Script que troca o modo (`dj` ou `multimidia`). Serve também para rodar pelo `adb shell`.
pub fn script(modo: &str) -> String {
    let lista = DESATIVAR.join(" ");
    let (cada, home, fim) = if modo == "dj" {
        ("pm disable-user --user 0 \"$p\"", "com.djos.android/.DjOsActivity", "pm grant com.djos.android android.permission.WRITE_EXTERNAL_STORAGE\nam start -n com.djos.android/.DjOsActivity")
    } else {
        ("pm enable \"$p\"", "com.android.launcher3/.Launcher", "am start -a android.intent.action.MAIN -c android.intent.category.HOME")
    };
    format!(
        "#!/system/bin/sh\n# gerado pelo DJ OS (src/modo.rs)\nE=/data/local/tmp/djos-modo\nmkdir -p $E\nchmod 755 $E\n\
         exec > $E/log.txt 2>&1\ndate\nfor p in {lista}; do {cada}; done\n\
         cmd package set-home-activity {home}\necho {modo} > $E/estado\nchmod 644 $E/estado $E/log.txt\n{fim}\necho fim\n"
    )
}

/// A central está no modo DJ? (sem o arquivo de estado: nunca trocou, é o Android normal)
pub fn modo_dj() -> bool {
    std::fs::read_to_string(ESTADO).is_ok_and(|s| s.trim() == "dj")
}

/// Troca o modo como root. O ajudante do celular, se estiver rodando, para (usa o mesmo serviço).
#[cfg(target_os = "android")]
pub fn trocar(dj: bool) -> Result<(), String> {
    let modo = if dj { "dj" } else { "multimidia" };
    let arq = format!("/data/data/com.djos.android/files/modo-{modo}.sh");
    std::fs::create_dir_all("/data/data/com.djos.android/files").map_err(|e| e.to_string())?;
    std::fs::write(&arq, script(modo)).map_err(|e| format!("{arq}: {e}"))?;
    for (k, v) in [("ctl.stop", "messi"), ("sys.messi.cmd", "/system/bin/sh"), ("sys.messi.param", arq.as_str()), ("ctl.start", "messi")] {
        let ok = std::process::Command::new("/system/bin/setprop").args([k, v]).status().map_err(|e| e.to_string())?;
        if !ok.success() {
            return Err(format!("setprop {k} falhou"));
        }
        if k == "ctl.stop" {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }
    log::info!("modo da central: trocando para {modo}");
    Ok(())
}

/// Memória livre do aparelho (MB), pelo /proc/meminfo.
fn memoria_livre_mb() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|t| t.lines().find(|l| l.starts_with("MemAvailable:"))?.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map_or(0, |kb| kb / 1024)
}

/// CONFIG → SISTEMA → Limpar memória: fecha os apps parados em segundo plano (os "em cache" do
/// Android, com `am kill-all`; o que está na tela, os serviços e o sistema ficam). Precisa da
/// permissão KILL_BACKGROUND_PROCESSES (manifesto). Demora ~2 s. Devolve a mensagem do aviso.
pub fn limpar_memoria() -> String {
    if !cfg!(target_os = "android") {
        return "Limpar memória: só na central".into();
    }
    let antes = memoria_livre_mb();
    let ok = std::process::Command::new("/system/bin/am").arg("kill-all").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let depois = memoria_livre_mb();
    log::info!("limpar memória: {antes} → {depois} MB livres (am kill-all ok={ok})");
    if !ok {
        return "Não deu para limpar a memória".into();
    }
    let livre = if depois >= 1024 { format!("{:.1} GB", depois as f64 / 1024.0).replace('.', ",") } else { format!("{depois} MB") };
    format!("Memória limpa: liberou {} MB · livre {livre}", depois.saturating_sub(antes))
}

/// Apaga uma música do pendrive/HD (menu de segurar no browser). Primeiro do jeito normal (o app
/// tem a permissão de escrita); se o Android recusar, como root pelo serviço `autorun` da iMotor
/// (o `messi` pode estar ocupado com o ajudante do celular). Volta quando o arquivo sumiu.
pub fn apagar(p: &std::path::Path) -> Result<(), String> {
    let e = match std::fs::remove_file(p) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => e,
    };
    #[cfg(target_os = "android")]
    if e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(30) {
        log::info!("apagar: sem permissão ({e}), indo pelo root");
        return apagar_root(p);
    }
    Err(e.to_string())
}

/// Caminho do mesmo arquivo visto pelo root: `/storage/<id>/...` do app é o disco montado em
/// `/mnt/media_rw/<id>/...`; a memória interna (`/storage/emulated/0`) é `/data/media/0`.
pub fn caminho_root(p: &std::path::Path) -> std::path::PathBuf {
    let s = p.to_string_lossy();
    if let Some(r) = s.strip_prefix("/storage/emulated/0/") {
        return std::path::PathBuf::from(format!("/data/media/0/{r}"));
    }
    if let Some(r) = s.strip_prefix("/storage/") {
        if !r.starts_with("emulated/") && !r.starts_with("self/") {
            return std::path::PathBuf::from(format!("/mnt/media_rw/{r}"));
        }
    }
    p.to_path_buf()
}

#[cfg(target_os = "android")]
fn apagar_root(p: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let q = |p: &std::path::Path| p.to_string_lossy().replace('\'', "'\\''");
    let dir = "/data/data/com.djos.android/files/ar/imotor";
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let sh = format!("{dir}/autorun.sh");
    std::fs::write(&sh, format!("#!/system/bin/sh\nrm -f '{}' '{}'\n", q(&caminho_root(p)), q(p))).map_err(|e| e.to_string())?;
    let _ = std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755));
    for (k, v) in [("persist.sys.storage", "/data/data/com.djos.android/files/ar"), ("ctl.start", "autorun")] {
        std::process::Command::new("/system/bin/setprop").args([k, v]).status().map_err(|e| e.to_string())?;
    }
    for _ in 0..40 {
        if !p.exists() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err("o Android não deixou apagar".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_nao_desativa_o_essencial() {
        for p in ["com.djos.android", "com.android.inputmethod.pinyin", "com.android.bluetooth", "com.android.systemui",
            "com.android.launcher3", "com.google.android.packageinstaller", "com.imotor.fan", "com.imotor.steerwheel",
            "com.android.settings", "com.android.providers.media.module"]
        {
            assert!(!DESATIVAR.contains(&p), "{p} não pode sair");
        }
        let dj = script("dj");
        assert!(dj.contains("set-home-activity com.djos.android/.DjOsActivity") && dj.contains("disable-user"));
        let mm = script("multimidia");
        assert!(mm.contains("set-home-activity com.android.launcher3/.Launcher") && mm.contains("pm enable") && !mm.contains("disable"));
    }

    #[test]
    fn caminho_do_disco_para_o_root() {
        use std::path::{Path, PathBuf};
        assert_eq!(caminho_root(Path::new("/storage/72CC888F7D5D8058/Músicas/a.mp3")), PathBuf::from("/mnt/media_rw/72CC888F7D5D8058/Músicas/a.mp3"));
        assert_eq!(caminho_root(Path::new("/storage/emulated/0/Music/a.mp3")), PathBuf::from("/data/media/0/Music/a.mp3"));
    }

    #[test]
    fn apaga_arquivo_comum() {
        let f = std::env::temp_dir().join(format!("djos-apagar-{}.mp3", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        assert!(apagar(&f).is_ok() && !f.exists());
        assert!(apagar(&f).is_ok(), "já apagado não é erro");
    }
}
