# Faz as duas imagens largas da marca, a partir da arte 4K de assets/brand. Pede o Pillow. uso: python tools/topo.py
#   kage-atualizacao.webp: a faixa da tela da atualização quando não há wallpaper em uso (o texto fica embaixo)
#   kage-notification-topo.jpg: a imagem de cima da notificação do Windows, no dobro dos 364 x 180 que ela mostra
from pathlib import Path

from PIL import Image, ImageChops, ImageFilter

MARCA = Path(__file__).resolve().parent.parent / "assets" / "brand"
FUNDO, LARANJA = (28, 28, 30), (255, 80, 16)


def recorta(imagem):
    return imagem.crop(imagem.getchannel("A").getbbox())


logo = recorta(Image.open(MARCA / "kage-logo-escuro-4k.webp").convert("RGBA"))
alfa = logo.getchannel("A")
# O símbolo vai até a primeira coluna vazia; o que vem depois é a palavra.
vazia = next(x for x in range(logo.width) if not alfa.crop((x, 0, x + 1, logo.height)).getbbox())
simbolo = recorta(logo.crop((0, 0, vazia, logo.height)))


def altura(imagem, h):
    return imagem.resize((round(imagem.width * h / imagem.height), round(h)), Image.LANCZOS)


def placa(h):
    """A placa da frente, a laranja, como máscara."""
    figura = altura(simbolo, h)
    laranja = figura.getchannel("B").point(lambda v: 255 if v < 130 else 0)
    return ImageChops.multiply(laranja, figura.getchannel("A"))


def cena(tamanho, h, centro):
    """O símbolo com telas iguais à dele saindo de trás, cada vez mais apagadas, e um clarão laranja."""
    largura, fundo_h = tamanho
    imagem = Image.new("RGB", tamanho, FUNDO)
    mascara, figura = placa(h), altura(simbolo, h)
    canto = round(centro[0] - figura.width / 2), round(centro[1] - figura.height / 2)
    luz = Image.new("L", tamanho)
    luz.paste(mascara, canto)
    luz = luz.resize((largura // 8, fundo_h // 8)).filter(ImageFilter.GaussianBlur(h / 30)).resize(tamanho, Image.BICUBIC)
    imagem.paste(LARANJA, (0, 0), luz.point(lambda v: v * 0.42))
    passo = h * 0.30, h * 0.105
    for n in range(7, 0, -1):
        camada = Image.new("L", tamanho)
        for lado in (-1, 1):
            camada.paste(mascara, (round(canto[0] + lado * passo[0] * n), round(canto[1] - lado * passo[1] * n)), mascara)
        # O fio de cada tela: ela menos ela mesma um pouco menor.
        fio = ImageChops.subtract(camada, camada.filter(ImageFilter.MinFilter(5)))
        forca = 0.95 ** n * (1 - n / 8)
        imagem.paste(FUNDO, (0, 0), camada.point(lambda v: v * 0.55))
        imagem.paste(LARANJA, (0, 0), camada.point(lambda v: v * 0.16 * forca))
        imagem.paste(LARANJA, (0, 0), fio.point(lambda v: v * 0.55 * forca))
    imagem.paste(figura, canto, figura)
    return imagem


def escala(imagem, tamanho):
    return imagem.resize(tamanho, Image.LANCZOS)


# Desenhadas no dobro e reduzidas, para os fios saírem lisos.
escala(cena((2392, 920), 560, (1196, 330)), (1196, 460)).save(MARCA / "kage-atualizacao.webp", quality=82, method=6)
escala(cena((1456, 720), 380, (728, 360)), (728, 360)).save(MARCA / "kage-notification-topo.jpg", quality=86, optimize=True, progressive=False)
