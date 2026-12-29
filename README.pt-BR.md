# <img src="icones/vivaz-64.png" width="40" align="top" alt=""> Vivaz

[English](README.md) · **Português**

Papéis de parede animados e interativos para Linux e Windows, em Rust, no espírito do Wallpaper Engine.

![Vagalumes, um dos exemplos incluídos](evidencias/capturas/vagalumes.png)

> Projeto independente, sem ligação com a Valve nem com os autores do Wallpaper Engine. Nenhum wallpaper da Oficina e
> nenhum arquivo do Wallpaper Engine faz parte deste repositório.

- **Vídeos e GIFs** via libmpv, com decodificação por hardware quando disponível
- **Shaders GLSL** compatíveis com o formato do Shadertoy (`mainImage`), incluindo buffers
- **Aparência** à escolha: seis temas para a janela (entre eles um retrô) e seis ícones para o aplicativo
- **Cenas** em camadas: paralaxe com o mouse, partículas, shaders e relógio
- **Reação ao som** do sistema (PulseAudio ou PipeWire no Linux, WASAPI no Windows)
- **Vários monitores**, cada um com seu wallpaper, e playlist com troca automática
- **Economia**: pausa com aplicativo em tela cheia, na bateria ou quando nada está visível (janela maximizada, no Windows, no X11 e no KDE)
- **Workshop da Steam**: encontra sozinho os itens baixados e reproduz vídeos, boa parte das cenas (`scene.pkg`) e páginas web
- **Bandeja do sistema**: próximo, aleatório ou escolha direta do papel de parede, pausa e som, sem abrir a janela (Windows e, no Linux, barras com StatusNotifierItem)
- **Português e inglês**, conforme o idioma do sistema ou a escolha em *Ajustes → Idioma*
- **Editor visual** para criar cenas com camadas, efeitos, máscaras pintadas à mão e propriedades ajustáveis

## Onde funciona

| Ambiente | Situação |
| --- | --- |
| Sway | Testado (sessão virtual, renderização por software) |
| X11 com Openbox | Testado (sessão virtual, renderização por software) |
| KDE Plasma 6 (Wayland) | Testado com GPU AMD e um monitor. Para manter os ícones à vista, o Vivaz troca o fundo do Plasma por um vazio enquanto está aberto e devolve o seu com `vivaz quit` |
| Hyprland, niri, river, COSMIC | Oferecem `wlr-layer-shell`; ainda não testados |
| Windows 11 | Testado com GPU AMD e um monitor, inclusive wallpapers web |
| GNOME no Wayland | **Não funciona**: o GNOME não implementa `wlr-layer-shell` |

Em ambientes que desenham ícones na área de trabalho, o wallpaper pode ficar na frente ou atrás deles.
Se não aparecer, experimente a opção correspondente em *Ajustes → Imagem*.

## Instalar

Os programas prontos para Windows, Arch/CachyOS e outras distribuições estão em
[Releases](https://github.com/LuckVidal07/Vivaz/releases). Para compilar por conta própria:

Requer Rust 1.89 ou mais novo e um compilador C. Não são necessários pacotes `-dev`.

```sh
cargo build --release
install -Dm755 target/release/vivaz ~/.local/bin/vivaz
install -Dm644 vivaz.desktop ~/.local/share/applications/vivaz.desktop
```

No Arch e no CachyOS, `ferramentas/pacote-arch.py` monta um pacote para `pacman -U`, que traz as dependências.

Bibliotecas usadas em tempo de execução:

| Para | Debian/Ubuntu | Fedora | Arch |
| --- | --- | --- | --- |
| Vídeos e sons | `libmpv2` | `mpv-libs` | `mpv` |
| Wallpapers web | `libwebkit2gtk-4.1-0` e `libgtk-layer-shell0` | `webkit2gtk4.1` e `gtk-layer-shell` | `webkit2gtk-4.1` e `gtk-layer-shell` |
| Reação ao som | `libpulse0` | `pulseaudio-libs` | `libpulse` |
| Interface no X11 | `libxkbcommon-x11-0` | `libxkbcommon-x11` | `libxkbcommon-x11` |

No Windows, o executável é gerado com `cargo build --release --target x86_64-pc-windows-gnu`; para vídeos e sons, ponha `libmpv-2.dll` ao lado dele. A `WebView2Loader.dll`, gerada na compilação, também precisa ir junto.

Para compilar só o motor e a linha de comando: `cargo build --release --no-default-features`.

## Usar

```sh
vivaz                              # interface gráfica
vivaz list                         # biblioteca
vivaz set aurora                   # em todos os monitores
vivaz set ~/Vídeos/mar.mp4 -o DP-1 # em um só
vivaz prop aurora velocidade=0.5 cor_topo=#ff40a0
vivaz playlist aurora vagalumes --interval 15
vivaz config --fps 30 --render-scale 0.5
vivaz config --language en         # auto, pt ou en
vivaz status
```

`vivaz set` inicia o daemon se for preciso. Para iniciar com a sessão use `vivaz autostart on`
ou, em compositores que não leem `~/.config/autostart`:

```
exec vivaz daemon        # Sway
exec-once = vivaz daemon # Hyprland
spawn-at-startup "vivaz" "daemon"  // niri
```

Configuração em `~/.config/vivaz/config.toml` (após editar à mão, `vivaz reload`).
Problemas: veja `~/.cache/vivaz/daemon.log`, ou rode `RUST_LOG=vivaz=debug vivaz daemon`.

## Wallpapers do Wallpaper Engine

Os itens baixados pela Steam aparecem na Biblioteca, mesmo com a janela já aberta. *Oficina da Steam* abre a busca no cliente
da Steam, onde se assinam novos itens; o Vivaz não baixa nada por conta própria. Se eles estiverem em outra pasta, use *Adicionar pasta…*
com a pasta `431960`.

O formato das cenas não é documentado; a compatibilidade foi obtida observando os arquivos instalados e comparando o
resultado com o original. O que funciona: camadas, efeitos com máscaras, partículas, esqueletos, textos,
scripts, sons, vídeos em texturas, paralaxe, propriedades do usuário e reação ao áudio. Para testar os seus itens e
gerar um relatório:

```sh
ferramentas/compatibilidade.sh ~/.local/share/Steam/steamapps/workshop/content/431960 evidencias
```

Para assinar e baixar itens da Oficina é preciso ter o Wallpaper Engine na Steam. Ele não precisa estar aberto.

Alguns efeitos usam texturas e funções da pasta `assets` do Wallpaper Engine. Ela é localizada sozinha se o
programa estiver instalado pela Steam (via Proton); sem ela, o Vivaz usa substitutos próprios para as mais comuns.

Presets, texturas trocadas pelo usuário, camadas criadas por script e dados da música tocando também funcionam.
Não funcionam: itens do tipo *application*, cenas 3D com modelos, tremor de câmera e sombras.

Páginas web rodam num processo separado e só leem a pasta do próprio wallpaper, mas têm acesso à internet.

## Criar wallpapers

Na aba **Criar**, dê um nome e adicione camadas pelo menu ou arrastando arquivos para a janela. Arraste no
canvas para mover, use *Pintar máscara* para limitar um efeito a uma região e *ligar* para que um campo seja
controlado por uma propriedade, que aparecerá na Biblioteca. Uma *camada de ajuste* aplica efeitos a tudo o
que está abaixo dela. O resultado é uma pasta comum em `~/.local/share/vivaz/wallpapers`, que pode ser
copiada para outra pessoa. O restante desta seção descreve o formato, para quem prefere editar à mão.

Coloque uma pasta com `wallpaper.toml` em `~/.local/share/vivaz/wallpapers`. Um arquivo
`.mp4`, `.png` ou `.glsl` avulso também serve. Os exemplos em [`wallpapers/`](wallpapers) são um bom começo.

### Shader

```toml
title = "Meu shader"
type = "shader"
file = "main.glsl"
channels = ["textura.png", "audio", "buffer:0"]   # iChannel0, 1 e 2

[[buffers]]                                       # opcional; lê o quadro anterior
file = "buffer.glsl"
channels = ["buffer:0"]

[properties.velocidade]                           # vira `uniform float velocidade`
type = "float"                                    # float, bool ou color
label = "Velocidade"
default = 1.0
min = 0.0
max = 3.0
```

Para oferecer os textos também em inglês (opcional, em qualquer tipo de wallpaper):

```toml
[translations.en]
title = "My shader"
description = "..."

[translations.en.labels]                          # rótulos das propriedades
velocidade = "Speed"
```

Uniforms do Shadertoy (`iTime`, `iResolution`, `iMouse`, `iDate`...) e mais: `iAudio`
(textura com espectro em y=0.25 e onda em y=0.75), `iBass`, `iMid`, `iTreble` e `iVolume`, de 0 a 1.

### Cena

Camadas desenhadas em ordem. Textos `"$nome"` recebem o valor da propriedade.

```toml
title = "Minha cena"
type = "scene"

[[layers]]
type = "image"          # image, particles, shader, clock ou adjust
file = "fundo.png"
parallax = 0.3

[[layers]]
type = "particles"
count = 200
color = "#ffffff"
velocity = [0.0, 0.05]  # alturas de tela por segundo
size = [0.004, 0.01]
```

Comuns a todas: `parallax`, `opacity`, `blend` (`normal`/`add`), `visible`, `bass_scale`.
Imagens: `height`, `position`, `color`, `scroll`, `sway`, `bob`, `spin`.
Partículas: `sprite`, `area`, `spread`, `turbulence`, `life`, `twinkle`, `stretch`.
Relógio: `format`, `font`, `height`, `position`, `color`.

Imagens e camadas `adjust` aceitam efeitos:

```toml
[[layers.effects]]
type = "ondas"          # a lista completa está em src/content/effects.rs
forca = 0.3
mask = "mascara.png"    # opcional; branco = efeito total
```

`vivaz render PASTA -o teste.png --time 5` gera um quadro sem abrir janela, útil ao desenvolver.

## Código

`engine.rs` é o laço principal; `backend/` cria as superfícies (Wayland, X11 e Windows); `content/` desenha cada
tipo de wallpaper (`content/we/` são as cenas do Wallpaper Engine); `gui/` traz a biblioteca e o editor; `gfx/` é a camada OpenGL; `tray/` é o ícone na bandeja; `ipc.rs` liga CLI e interface ao daemon.

## Consumo

- Cenas e páginas web seguem o limite de quadros dos Ajustes. Na primeira execução ele vem do Wallpaper Engine, se estiver instalado; senão, é 30. Vídeos usam a taxa do próprio arquivo.
- Com o papel de parede coberto (janela maximizada ou tela cheia), a tela bloqueada ou o monitor desligado, param o desenho, os vídeos, o som e a captura de áudio.
- Camadas fora da tela ou transparentes não são processadas.
- Suavização de bordas (MSAA) x2, x4 ou x8, como no Wallpaper Engine: `vivaz config --msaa 4`. Só é usada nas cenas com bordas inclinadas ou malhas; as cenas do próprio editor do Vivaz ainda não a usam.

Medições comparando com o Wallpaper Engine num PC com Windows estão em [`evidencias/benchmark`](evidencias/benchmark/benchmark.md).

## Licença

O código do Vivaz usa a licença [MIT](LICENSE). A libmpv não faz parte do repositório; algumas compilações dela são GPL, o que traz
obrigações a quem as distribuir junto. Wallpaper Engine e Steam são marcas de seus donos.
