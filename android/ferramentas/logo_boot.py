#!/usr/bin/env python3
"""Gera a logo de boot das centrais iMotor (RK3326) a partir de qualquer imagem.

Uso:  python3 logo_boot.py minha-logo.png pasta-de-saida [largura altura]
      (padrão 1280 720, a tela de 9"; use o tamanho real da sua tela)

Sai na pasta:
  logo_WxH.ppm              logo do Android (BGR, na posição da tela)
  uboot_logo_WxH_90.ppm     logo do u-boot (RGB, girada 90° no sentido horário)
  bootanimation.zip         a logo pulsando de leve (no lugar da animação "android")

Formato conferido com a logo original da central: cabeçalho "P3\\nW H\\n255\\n" mas pixels
binários (não é PPM padrão). Precisa do Pillow (pip install pillow).
Como instalar na central: GUIA-CENTRAL-MULTIMIDIA.md, parte "Logo de quando liga".
"""
import math
import sys
import zipfile
from pathlib import Path

from PIL import Image, ImageEnhance


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    entrada, saida = Path(sys.argv[1]), Path(sys.argv[2])
    w, h = (int(sys.argv[3]), int(sys.argv[4])) if len(sys.argv) >= 5 else (1280, 720)
    saida.mkdir(parents=True, exist_ok=True)

    # A logo ocupa até 85% da altura (ou da largura), no centro de um fundo preto.
    logo = Image.open(entrada).convert("RGB")
    k = min(h * 0.85 / logo.height, w * 0.85 / logo.width)
    logo = logo.resize((max(1, int(logo.width * k)), max(1, int(logo.height * k))), Image.LANCZOS)
    tela = Image.new("RGB", (w, h))
    tela.paste(logo, ((w - logo.width) // 2, (h - logo.height) // 2))

    r, g, b = tela.split()
    (saida / f"logo_{w}x{h}.ppm").write_bytes(f"P3\n{w} {h}\n255\n".encode() + Image.merge("RGB", (b, g, r)).tobytes())
    girada = tela.transpose(Image.Transpose.ROTATE_270)
    (saida / f"uboot_logo_{w}x{h}_90.ppm").write_bytes(f"P3\n{h} {w}\n255\n".encode() + girada.tobytes())

    # Animação: só o pedaço com desenho (centrado, para casar com a logo parada), brilho de
    # 75% a 100% em 3 s, 15 quadros por segundo. O zip tem que ser sem compressão.
    caixa = tela.convert("L").point(lambda v: 255 if v > 12 else 0).getbbox() or (0, 0, w, h)
    meia_w = max(w // 2 - caixa[0], caixa[2] - w // 2) + 8
    meia_h = max(h // 2 - caixa[1], caixa[3] - h // 2) + 8
    meia_w, meia_h = min(meia_w, w // 2), min(meia_h, h // 2)
    corte = tela.crop((w // 2 - meia_w, h // 2 - meia_h, w // 2 + meia_w, h // 2 + meia_h))
    zip_path = saida / "bootanimation.zip"
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_STORED) as z:
        z.writestr("desc.txt", f"{corte.width} {corte.height} 15\np 0 0 part0\n")
        n = 45
        for i in range(n):
            quadro = ImageEnhance.Brightness(corte).enhance(0.875 + 0.125 * math.cos(2 * math.pi * i / n))
            tmp = saida / ".quadro.png"
            quadro.save(tmp, optimize=True)
            z.write(tmp, f"part0/{i:03d}.png")
            tmp.unlink()
    print(f"pronto em {saida}: logo_{w}x{h}.ppm, uboot_logo_{w}x{h}_90.ppm, bootanimation.zip")


if __name__ == "__main__":
    main()
