#!/usr/bin/env python3
"""Mede uma gravação de seno (WAV PCM 16 ou 24 bits): pico, ganho e distorção por harmônicas.

Uso: medir-ganho.py gravacao.wav [freq_hz=1000] [nivel_entrada_dbfs]
Toque um seno puro, grave a saída (loopback), e rode uma vez por posição do botão.
Com o nível do seno de entrada, mostra também o ganho em dB (saída - entrada).
Só biblioteca padrão; WAV float de 32 bits não é lido (grave em 24 bits).
"""
import math, struct, sys, wave


def ler(path):
    with wave.open(path, "rb") as w:
        ch, sw, fs, n = w.getnchannels(), w.getsampwidth(), w.getframerate(), w.getnframes()
        raw = w.readframes(n)
    if sw == 2:
        v = struct.unpack("<%dh" % (len(raw) // 2), raw)
        full = 32768.0
    elif sw == 3:
        v = [int.from_bytes(raw[i:i + 3], "little", signed=True) for i in range(0, len(raw) - 2, 3)]
        full = 8388608.0
    else:
        sys.exit("só PCM de 16 ou 24 bits")
    return [x / full for x in v[0::ch]], fs  # canal esquerdo


def goertzel(x, fs, f):
    w = 2 * math.pi * f / fs
    c = 2 * math.cos(w)
    s1 = s2 = 0.0
    for v in x:
        s0 = v + c * s1 - s2
        s2, s1 = s1, s0
    p = s1 * s1 + s2 * s2 - c * s1 * s2
    return 2 * math.sqrt(max(p, 0.0)) / len(x)  # amplitude de pico


def db(a):
    return 20 * math.log10(a) if a > 1e-12 else -240.0


def main():
    path = sys.argv[1]
    f0 = float(sys.argv[2]) if len(sys.argv) > 2 else 1000.0
    ref = float(sys.argv[3]) if len(sys.argv) > 3 else None
    x, fs = ler(path)
    x = x[len(x) // 4: -len(x) // 4]  # tira começo e fim (rampas, silêncio)
    if len(x) < fs // 2:
        sys.exit("gravação curta demais")
    pico = max(abs(v) for v in x)
    # Achatamento: trechos de 3+ amostras seguidas coladas no pico (um seno limpo não tem).
    lsb = 2.0 ** -23
    run = trechos = 0
    for v in x:
        if abs(v) >= pico - 2 * lsb:
            run += 1
            if run == 3:
                trechos += 1
        else:
            run = 0
    h = [goertzel(x, fs, f0 * k) for k in range(1, 8) if f0 * k < fs / 2]
    thd = math.sqrt(sum(a * a for a in h[1:])) / h[0] if h[0] > 0 else float("nan")
    print(f"pico {db(pico):+.2f} dBFS | fundamental {db(h[0]):+.2f} dBFS" +
          (f" | ganho {db(h[0]) - ref:+.2f} dB" if ref is not None else ""))
    print(f"THD (2ª a 7ª harmônica) {100 * thd:.3f} % ({db(thd):.1f} dB)")
    print("harmônicas (dB re fundamental): " +
          " ".join(f"{k + 2}ª {db(a / h[0]):.0f}" for k, a in enumerate(h[1:])))
    print(f"trechos achatados no pico: {trechos}" + ("  <- clip" if trechos else ""))


main()
