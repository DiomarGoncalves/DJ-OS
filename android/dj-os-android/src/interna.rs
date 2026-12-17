//! Memória interna da central ("🏠 Músicas internas"): copiar músicas do pendrive/HD para ela e
//! tirar de lá. A pasta é do próprio app, então não precisa de root nem de permissão.
//!
//! A cópia mantém a data de modificação do original: a chave da análise salva é nome + tamanho +
//! data, então a música copiada já chega com BPM, tom, waveform e cues.

use std::path::{Path, PathBuf};

pub fn pasta() -> PathBuf {
    crate::import::internal_dir()
}

/// Está dentro da memória interna (a pasta em si não conta).
pub fn contem(p: &Path) -> bool {
    let r = pasta();
    p != r && p.starts_with(&r)
}

/// Já está no aparelho (memória interna, Music, Download, gravações): não tem por que copiar.
pub fn no_aparelho(p: &Path) -> bool {
    p.starts_with("/storage/emulated") || p.starts_with(crate::app::data_dir())
}

/// O que copiar de `alvo` e para onde. Uma música vai solta na memória interna; uma pasta vai
/// com o nome dela e as subpastas.
pub fn planejar(alvo: &Path) -> Vec<(PathBuf, PathBuf)> {
    planejar_em(alvo, &pasta())
}

fn planejar_em(alvo: &Path, destino: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut v = Vec::new();
    if alvo.is_dir() {
        let nome = alvo.file_name().map(|n| n.to_os_string()).unwrap_or_else(|| "pendrive".into());
        juntar(alvo, &destino.join(nome), &mut v, 8);
    } else if let Some(n) = alvo.file_name() {
        v.push((alvo.to_path_buf(), destino.join(n)));
    }
    v
}

fn juntar(de: &Path, para: &Path, v: &mut Vec<(PathBuf, PathBuf)>, fundo: usize) {
    let Ok(rd) = std::fs::read_dir(de) else { return };
    let mut itens: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    itens.sort();
    for p in itens {
        let Some(n) = p.file_name() else { continue };
        if n.to_string_lossy().starts_with('.') {
            continue;
        }
        if p.is_dir() {
            if fundo > 0 {
                juntar(&p, &para.join(n), v, fundo - 1);
            }
        } else if crate::library::is_audio(&p) {
            v.push((p.clone(), para.join(n)));
        }
    }
}

/// Copia um arquivo mantendo a data de modificação. Já existe com o mesmo tamanho: não copia de
/// novo (`Ok(false)`). Cópia pela metade (memória cheia, pendrive saiu) não fica para trás.
pub fn copiar_arquivo(de: &Path, para: &Path) -> std::io::Result<bool> {
    let md = std::fs::metadata(de)?;
    if std::fs::metadata(para).is_ok_and(|m| m.len() == md.len()) {
        return Ok(false);
    }
    if let Some(d) = para.parent() {
        std::fs::create_dir_all(d)?;
    }
    let nome = para.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = para.with_file_name(format!(".{nome}.parcial"));
    let r = (|| {
        std::fs::copy(de, &tmp)?;
        let f = std::fs::OpenOptions::new().write(true).open(&tmp)?;
        f.set_modified(md.modified()?)?;
        drop(f);
        std::fs::rename(&tmp, para)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.map(|_| true)
}

/// Tira uma música ou pasta da memória interna (só de dentro dela) e as pastas que ficarem vazias.
pub fn tirar(p: &Path) -> std::io::Result<()> {
    if !contem(p) {
        return Err(std::io::Error::other("não está na memória interna"));
    }
    tirar_em(p, &pasta())
}

fn tirar_em(p: &Path, raiz: &Path) -> std::io::Result<()> {
    if p.is_dir() {
        std::fs::remove_dir_all(p)?;
    } else {
        match std::fs::remove_file(p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    let mut d = p.parent();
    while let Some(x) = d {
        if x == raiz || !x.starts_with(raiz) || std::fs::remove_dir(x).is_err() {
            break;
        }
        d = x.parent();
    }
    Ok(())
}

/// Espaço livre (bytes) na memória interna.
pub fn livre() -> Option<u64> {
    crate::import::free_space(&pasta())
}

/// "1,4 GB" / "350 MB".
pub fn tamanho(b: u64) -> String {
    if b >= 1_000_000_000 {
        format!("{:.1} GB", b as f64 / 1e9).replace('.', ",")
    } else {
        format!("{} MB", (b / 1_000_000).max(1))
    }
}

/// Resultado de uma cópia feita por trás.
#[derive(Debug, Default)]
pub struct Copia {
    pub copiadas: Vec<PathBuf>,
    pub ja_tinha: usize,
    pub bytes: u64,
    pub erro: Option<String>,
}

/// Copia tudo de `plano` (por ordem), parando no primeiro erro. `andou(feitos, total)` a cada música.
pub fn copiar(plano: &[(PathBuf, PathBuf)], mut andou: impl FnMut(usize, usize)) -> Copia {
    let mut c = Copia::default();
    let total_bytes: u64 = plano.iter().filter_map(|(de, _)| std::fs::metadata(de).ok()).map(|m| m.len()).sum();
    let destino = plano.first().and_then(|(_, para)| para.ancestors().find(|a| a.is_dir()).map(Path::to_path_buf));
    if let Some(livre) = destino.as_deref().and_then(crate::import::free_space) {
        // Folga de 300 MB: a central não pode ficar sem nada (gravação, análise, sistema).
        if total_bytes + 300_000_000 > livre {
            c.erro = Some(format!("falta espaço: precisa {}, tem {} livre", tamanho(total_bytes), tamanho(livre)));
            return c;
        }
    }
    for (k, (de, para)) in plano.iter().enumerate() {
        andou(k, plano.len());
        match copiar_arquivo(de, para) {
            Ok(true) => {
                c.bytes += std::fs::metadata(para).map(|m| m.len()).unwrap_or(0);
                c.copiadas.push(para.clone());
            }
            Ok(false) => c.ja_tinha += 1,
            Err(e) => {
                let nome = de.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                c.erro = Some(if e.raw_os_error() == Some(28) { "memória cheia".to_string() } else { format!("{nome}: {e}") });
                break;
            }
        }
    }
    andou(plano.len(), plano.len());
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copia_mantem_a_analise_e_tira_sem_deixar_pasta_vazia() {
        let base = std::env::temp_dir().join(format!("djos-interna-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let hd = base.join("hd/Funk 2026");
        let interna = base.join("interna");
        std::fs::create_dir_all(hd.join("sub")).unwrap();
        std::fs::create_dir_all(&interna).unwrap();
        std::fs::write(hd.join("a.mp3"), vec![1u8; 5000]).unwrap();
        std::fs::write(hd.join("sub/b.mp3"), vec![2u8; 3000]).unwrap();
        std::fs::write(hd.join("capa.jpg"), b"x").unwrap();
        // Data antiga no original: a cópia tem que ficar com a mesma.
        let antiga = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::options().write(true).open(hd.join("a.mp3")).unwrap().set_modified(antiga).unwrap();

        let plano = planejar_em(&hd, &interna);
        assert_eq!(plano.len(), 2, "só as músicas, com a subpasta");
        assert_eq!(plano[0].1, interna.join("Funk 2026/a.mp3"));
        assert_eq!(plano[1].1, interna.join("Funk 2026/sub/b.mp3"));

        let c = copiar(&plano, |_, _| {});
        assert!(c.erro.is_none(), "{:?}", c.erro);
        assert_eq!(c.copiadas.len(), 2);
        assert_eq!(c.bytes, 8000);
        let copiada = interna.join("Funk 2026/a.mp3");
        assert_eq!(std::fs::metadata(&copiada).unwrap().modified().unwrap(), antiga);
        assert_eq!(dj_os_analise::store::key(&copiada), dj_os_analise::store::key(&hd.join("a.mp3")), "mesma chave da análise");

        // De novo: não copia o que já está lá.
        let c = copiar(&plano, |_, _| {});
        assert_eq!((c.copiadas.len(), c.ja_tinha), (0, 2));

        // Música solta vai direto na raiz.
        assert_eq!(planejar_em(&hd.join("a.mp3"), &interna)[0].1, interna.join("a.mp3"));

        // Tirar a última música da subpasta leva a subpasta junto, mas não a raiz.
        tirar_em(&interna.join("Funk 2026/sub/b.mp3"), &interna).unwrap();
        assert!(!interna.join("Funk 2026/sub").exists());
        assert!(interna.join("Funk 2026/a.mp3").exists());
        tirar_em(&interna.join("Funk 2026"), &interna).unwrap();
        assert!(!interna.join("Funk 2026").exists());
        assert!(interna.is_dir());
        // O original ficou intacto.
        assert!(hd.join("a.mp3").exists() && hd.join("sub/b.mp3").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
