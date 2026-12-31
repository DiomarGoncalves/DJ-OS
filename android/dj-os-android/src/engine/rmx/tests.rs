//! Testes das máquinas de efeito.

use super::*;

const FS: f64 = 48000.0;
const BPM: f64 = 120.0;

/// Música de teste: três tons lisos (um em cada faixa), sem estalo nenhum.
fn onda(i: usize) -> Quadro {
    let t = i as f64 / FS;
    let s = |f: f64, a: f64| (2.0 * std::f64::consts::PI * f * t).sin() * a;
    let v = (s(80.0, 0.3) + s(700.0, 0.12) + s(4000.0, 0.03)) as f32;
    [v, v]
}

/// Toca `seg` segundos chamando `muda(bloco, params)` antes de cada bloco de 64.
fn toca(seg: f64, mut muda: impl FnMut(usize, &mut Params, &mut Rmx)) -> Vec<Quadro> {
    let mut r = Rmx::new(FS);
    let mut p = Params::default();
    r.set(p);
    let mut out = Vec::new();
    for b in 0..(seg * FS / 64.0) as usize {
        let antes = p;
        muda(b, &mut p, &mut r);
        if p != antes {
            r.set(p);
        }
        let mut x: [Quadro; 64] = std::array::from_fn(|i| onda(b * 64 + i));
        let beats = (b * 64) as f64 / FS * BPM / 60.0;
        r.process(&mut x, Some((beats, BPM)));
        out.extend_from_slice(&x);
    }
    out
}

fn seco(n: usize) -> Vec<Quadro> {
    (0..n).map(onda).collect()
}

fn pico(x: &[Quadro]) -> f32 {
    x.iter().fold(0.0, |a, q| a.max(q[0].abs()).max(q[1].abs()))
}

fn salto(x: &[Quadro]) -> f32 {
    x.windows(2).fold(0.0, |a, w| a.max((w[1][0] - w[0][0]).abs()))
}

fn diferenca(a: &[Quadro], b: &[Quadro]) -> f32 {
    a.iter().zip(b).fold(0.0, |m, (x, y)| m.max((x[0] - y[0]).abs()).max((x[1] - y[1]).abs()))
}

fn bloco(seg: f64) -> usize {
    (seg * FS / 64.0) as usize
}

/// Cada efeito das duas máquinas: nome e como ligar na força `v` (0 a 1).
type Liga = Box<dyn Fn(&mut Params, f32)>;
fn efeitos() -> Vec<(String, Liga)> {
    let mut l: Vec<(String, Liga)> = Vec::new();
    for c in 0..CENAS {
        l.push((format!("cena {c}"), Box::new(move |p, v| p.cenas[c] = Cena { on: v > 0.0, v, ..p.cenas[c] })));
    }
    for k in 0..4 {
        for s in [-1.0f32, 1.0] {
            l.push((format!("isolate 1 {k} {s:+}"), Box::new(move |p, v| p.iso1[k] = Faixas { on: v > 0.0, v: [v * s; 3], sub: 0.5 })));
        }
    }
    for k in 0..6 {
        for s in [-1.0f32, 1.0] {
            l.push((format!("isolate 2 {k} {s:+}"), Box::new(move |p, v| p.iso2[k] = Faixas { on: v > 0.0, v: [v * s; 3], sub: 0.5 })));
        }
        l.push((format!("alavanca {k}"), Box::new(move |p, v| p.alav[k] = Alavancas { on: v > 0.0, v: [v > 0.0, v > 0.0, k != 4 && v > 0.0], sub: 0.7 })));
    }
    for k in 0..3 {
        for q in 1..3 {
            l.push((format!("release {k} pos {q}"), Box::new(move |p, v| {
                p.solta1 = k;
                p.solta1_pos = if v > 0.0 { q } else { 0 };
            })));
        }
    }
    for q in 1..3 {
        l.push((format!("release echo {q}"), Box::new(move |p, v| p.solta2 = if v > 0.0 { q } else { 0 })));
    }
    l.push(("roll 1/2".into(), Box::new(|p, v| p.roll = if v > 0.0 { 0.5 } else { 0.0 })));
    l
}

/// Tudo no meio (mesmo com efeitos escolhidos): a música sai com os mesmos números.
#[test]
fn parado_nao_mexe_na_musica() {
    let a = toca(1.0, |_, _, _| {});
    assert_eq!(diferenca(&a, &seco(a.len())), 0.0);
    let b = toca(1.0, |b, p, _| {
        if b == 5 {
            p.iso1.iter_mut().chain(p.iso2.iter_mut()).for_each(|f| f.on = true);
            p.alav.iter_mut().for_each(|f| f.on = true);
            p.cenas.iter_mut().for_each(|c| c.on = true);
        }
    });
    assert_eq!(diferenca(&b, &seco(b.len())), 0.0);
}

/// Cada efeito muda o som, não estoura, não vira lixo (NaN) e some depois de desligado.
#[test]
fn cada_efeito_funciona_e_volta() {
    let mut ruins = Vec::new();
    for (nome, liga) in efeitos() {
        for v in [0.3f32, 0.65, 1.0] {
            let o = toca(9.0, |b, p, _| {
                if b == bloco(0.5) {
                    liga(p, v);
                }
                if b == bloco(2.5) {
                    liga(p, 0.0);
                }
            });
            let s = seco(o.len());
            let (i, f) = (bloco(0.5) * 64, bloco(2.5) * 64);
            let mudou = diferenca(&o[i..f], &s[i..f]);
            let fim = o.len() - 9600;
            let resto = diferenca(&o[fim..], &s[fim..]);
            let pk = pico(&o);
            if !o.iter().all(|q| q[0].is_finite() && q[1].is_finite()) || mudou < 0.01 || resto > 1e-3 || pk > 1.6 {
                ruins.push(format!("{nome} em {v}: mudou {mudou:.3}, resto {resto:.5}, pico {pk:.2}"));
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Ligar, girar e soltar não estala: o maior degrau do som fica perto do da própria música.
#[test]
fn sem_estalos() {
    let base = salto(&seco(48000));
    let mut ruins = Vec::new();
    for (nome, liga) in efeitos() {
        // Ásperos de propósito: NOISE, CRUSH, DRIVE e a distorção.
        if ["cena 2", "cena 7", "isolate 1 3 +1", "isolate 2 2 +1"].contains(&nome.as_str()) {
            continue;
        }
        let o = toca(4.0, |b, p, _| {
            let t = b as f64 * 64.0 / FS;
            if t > 0.5 && t < 1.5 {
                liga(p, (((t - 0.5) * 20.0).ceil() / 20.0) as f32);
            } else if (1.5..2.3).contains(&t) {
                liga(p, 1.0);
            } else if t >= 2.3 {
                liga(p, 0.0);
            }
        });
        // Efeito que soma eco deixa a onda mais alta: o degrau dela cresce junto.
        let s = salto(&o) / base / (pico(&o) / pico(&seco(48000))).max(1.0);
        if std::env::var_os("DJOS_ONDE").is_some() {
            println!("{nome:22} {s:.1}×");
        }
        // Back spin toca a 3×: o degrau da própria onda é 3× maior.
        if s > if nome.starts_with("release 2") { 4.0 } else { 3.0 } {
            ruins.push(format!("{nome}: {s:.1}×"));
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

#[test]
fn faixas_somadas_devolvem_o_volume() {
    let mut d = blocos::Divisor::new(FS as f32);
    for f in [40.0, 250.0, 800.0, 2500.0, 9000.0] {
        let mut pk = 0.0f32;
        d.zera();
        for i in 0..48000 {
            let v = (2.0 * std::f64::consts::PI * f * i as f64 / FS).sin() as f32;
            let b = d.passo([v, v]);
            if i > 24000 {
                pk = pk.max((b[0][0] + b[1][0] + b[2][0]).abs());
            }
        }
        assert!((pk - 1.0).abs() < 0.02, "{f} Hz: {pk}");
    }
}

/// Só a bateria: a música em silêncio.
fn bateria(seg: f64, mut muda: impl FnMut(usize, &mut Params, &mut Rmx)) -> Vec<Quadro> {
    let mut r = Rmx::new(FS);
    let mut p = Params::default();
    r.set(p);
    let mut out = Vec::new();
    for b in 0..(seg * FS / 64.0) as usize {
        muda(b, &mut p, &mut r);
        r.set(p);
        let mut x = [[0.0f32; 2]; 64];
        r.process(&mut x, Some(((b * 64) as f64 / FS * BPM / 60.0, BPM)));
        out.extend_from_slice(&x);
    }
    out
}

/// Começos de som (silêncio de 20 ms e depois barulho), em batidas.
fn toques(x: &[Quadro]) -> Vec<f64> {
    let mut v = Vec::new();
    let mut quieto = 48000;
    for (i, q) in x.iter().enumerate() {
        if q[0].abs() > 0.02 {
            if quieto > 960 {
                v.push(i as f64 / FS * BPM / 60.0);
            }
            quieto = 0;
        } else {
            quieto += 1;
        }
    }
    v
}

#[test]
fn roll_da_bateria_cai_na_batida() {
    // HI HAT (curto) em 1/2 batida, apertado fora do tempo: com QUANTIZE cai na grade.
    let o = bateria(3.0, |b, p, _| {
        p.bat1.sel = 3;
        p.bat1.rolls = if b > bloco(0.6) { 1 << 2 } else { 0 };
    });
    let t = toques(&o);
    assert!(t.len() >= 8, "{t:?}");
    assert!(t.iter().all(|x| ((x * 2.0).round() / 2.0 - x).abs() < 0.01), "{t:?}");
}

#[test]
fn overdub_repete_a_cada_quatro_batidas_e_apaga() {
    let o = bateria(9.0, |b, p, r| {
        p.bat1.overdub = true;
        if b == bloco(0.26) {
            r.set(*p);
            r.pad(0, 3);
        }
        if b == bloco(7.0) {
            r.apagar(0, 3);
        }
    });
    let t = toques(&o);
    // Na hora (0,52), depois acertado para 0,5 + 4 e + 8 e + 12; apagado depois da batida 14.
    assert_eq!(t.len(), 4, "{t:?}");
    assert!((t[1] - 4.5).abs() < 0.01 && (t[3] - 12.5).abs() < 0.01, "{t:?}");
}

#[test]
fn todos_os_sons_tocam() {
    for maq in 0..2 {
        for banco in 0..4u8 {
            for som in 0..4 {
                let o = bateria(0.2, |b, p, r| {
                    p.bat1.banco = banco;
                    p.bat2.banco = banco;
                    if b == 2 {
                        r.pad(maq, som);
                    }
                });
                let pk = pico(&o);
                assert!((0.2..1.0).contains(&pk), "máquina {maq} {}: {pk}", NOMES[banco as usize][som]);
            }
        }
    }
}

#[test]
fn alvo_so_num_deck() {
    let mut r = Rmx::new(FS);
    r.set(Params { alvo: 2, ..Default::default() });
    let alvos: Vec<f32> = r.envio.iter().map(|e| e.target).collect();
    assert_eq!(alvos, [0.0, 1.0, 0.0, 0.0]);
    assert!(!r.alvo_master());
}

/// Quanto cada efeito pesa (em % de um bloco), para escolher os limites. Rodar na central também:
/// `cargo test --release peso_de_cada_efeito -- --ignored --nocapture`
#[test]
#[ignore]
fn peso_de_cada_efeito() {
    let mede = |liga: &dyn Fn(&mut Params)| {
        let mut r = Rmx::new(FS);
        let mut p = Params::default();
        liga(&mut p);
        r.set(p);
        let n = 750;
        let mut t0 = std::time::Instant::now();
        for b in 0..n + 100 {
            if b == 100 {
                t0 = std::time::Instant::now();
            }
            let mut x: [Quadro; 64] = std::array::from_fn(|i| onda(b * 64 + i));
            r.process(&mut x, Some(((b * 64) as f64 / FS * BPM / 60.0, BPM)));
        }
        t0.elapsed().as_secs_f64() / (n as f64 * 64.0 / FS) * 100.0
    };
    println!("{:22} {:6.2}%", "nada", mede(&|_| {}));
    for (nome, liga) in efeitos() {
        println!("{nome:22} {:6.2}%", mede(&|p| liga(p, 0.7)));
    }
    println!("{:22} {:6.2}%", "TUDO", mede(&|p| efeitos().iter().for_each(|(n, l)| if !n.contains("release") { l(p, 0.7) })));
}

/// Fora de uso, a máquina espera a cauda mais longa acabar, dorme sem estalo e a música volta a
/// passar com os mesmos números; ao acordar, o back spin não traz som de antes de dormir.
#[test]
fn dorme_depois_da_cauda_e_acorda_limpa() {
    let mut r = Rmx::new(FS);
    let mut p = Params { eco: 1.0, ..Params::default() };
    p.iso2[0] = Faixas { on: true, v: [1.0; 3], sub: 1.0 };
    p.cenas[4] = Cena { on: true, v: 1.0, s1: 1.0, s2: 0.0 };
    r.set(p);
    let mut dormiu = None;
    let mut out = Vec::new();
    for b in 0..bloco(150.0) {
        if b == bloco(4.0) {
            r.set(Params { usa: 0, eco: 1.0, ..Params::default() });
        }
        let mut x: [Quadro; 64] = std::array::from_fn(|i| onda(b * 64 + i));
        r.process(&mut x, Some(((b * 64) as f64 / FS * BPM / 60.0, BPM)));
        if b > bloco(6.0) {
            out.extend_from_slice(&x);
        }
        if dormiu.is_some() {
            assert!((0..64).all(|i| x[i] == onda(b * 64 + i)), "dormindo, a música passa igual");
        } else if r.dorme() {
            dormiu = Some(b);
        }
    }
    let s = dormiu.expect("não dormiu") as f64 * 64.0 / FS - 4.0;
    println!("dormiu {s:.0} s depois de sair de uso");
    assert!(s > 2.0);
    assert!(salto(&out) < 2.0 * salto(&seco(48000)), "estalo ao dormir: {}", salto(&out));
    r.set(Params::default());
    r.set(Params { solta1: 2, solta1_pos: 1, ..Params::default() });
    for _ in 0..bloco(0.5) {
        let mut x = [[0.0f32; 2]; 64];
        r.process(&mut x, None);
        assert!(pico(&x) < 1e-3, "som velho no back spin: {}", pico(&x));
    }
}
