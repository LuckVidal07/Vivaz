# Benchmark: Vivaz e Wallpaper Engine

Medido em 27/12/2026. Médias de duas rodadas; todos os valores estão em `medicoes.csv`. Menor é melhor.

## GPU, motor 3D (%)

| Wallpaper | Wallpaper Engine | Vivaz 0.3.0 | Vivaz 0.4.0 |
|---|---|---|---|
| Crown of Midnight | 7,3 | 3,2 | 2,5 |
| Ender Spartan (4K) | 15,4 | 26,9 | 18,6 |
| [AI Art] Eagle | 14,8 | 12,6 | 10,7 |
| Pokemon Emerald (video) | 0,7 | 2,6 | 1,7 |

## GPU, decodificador de vídeo (%)

| Wallpaper | Wallpaper Engine | Vivaz 0.3.0 | Vivaz 0.4.0 |
|---|---|---|---|
| Crown of Midnight | 0,0 | 0,0 | 0,0 |
| Ender Spartan (4K) | 0,0 | 0,0 | 0,0 |
| [AI Art] Eagle | 0,0 | 0,0 | 0,0 |
| Pokemon Emerald (video) | 26,5 | 8,3 | 8,6 |

## CPU (% de um núcleo)

| Wallpaper | Wallpaper Engine | Vivaz 0.3.0 | Vivaz 0.4.0 |
|---|---|---|---|
| Crown of Midnight | 2,3 | 5,7 | 5,0 |
| Ender Spartan (4K) | 2,4 | 7,0 | 5,2 |
| [AI Art] Eagle | 2,2 | 8,6 | 5,8 |
| Pokemon Emerald (video) | 3,0 | 10,1 | 7,4 |

## Memória RAM (MB)

| Wallpaper | Wallpaper Engine | Vivaz 0.3.0 | Vivaz 0.4.0 |
|---|---|---|---|
| Crown of Midnight | 124 | 203 | 186 |
| Ender Spartan (4K) | 258 | 190 | 184 |
| [AI Art] Eagle | 260 | 193 | 188 |
| Pokemon Emerald (video) | 145 | 341 | 341 |

## Memória de vídeo (MB)

| Wallpaper | Wallpaper Engine | Vivaz 0.3.0 | Vivaz 0.4.0 |
|---|---|---|---|
| Crown of Midnight | 327 | 357 | 341 |
| Ender Spartan (4K) | 492 | 735 | 627 |
| [AI Art] Eagle | 357 | 710 | 504 |
| Pokemon Emerald (video) | 214 | 533 | 448 |

## Condições

- Windows 11, Radeon RX 9060 XT, um monitor de 2560x1440 a 180 Hz.
- Limite de 25 fps nos dois programas. O vídeo toca a 30 fps no Vivaz, a taxa do próprio arquivo.
- Som ligado; opção "light" do Crown of Midnight ligada nos dois.
- Wallpaper Engine com MSAA x2, pós-processamento ligado e resolução cheia. O Vivaz não tem MSAA.
- Um programa por vez, os quatro wallpapers em sequência, 3 s de espera e 4 s de medição em cada um.
- Valores dos contadores de desempenho do Windows, somando só os processos de cada programa (`medir.ps1`).

## Cuidados ao interpretar

- São só quatro wallpapers e medições curtas. A CPU variou até quase o dobro entre rodadas (Eagle na 0.3.0: 11,1% e 6,1%).
- A porcentagem de GPU depende da frequência da placa no momento, que não foi fixada nem registrada.
- O Wallpaper Engine foi medido uma vez, antes da 0.4.0, e a taxa real de quadros dele não foi conferida.
- A luz do Crown na 0.3.0 foi medida à parte, logo depois da sequência.
- A memória de vídeo inclui restos do wallpaper anterior que o driver ainda não devolveu.
- Uma primeira rodada da 0.3.0 foi descartada: o Wallpaper Engine ainda estava aberto por trás.

---

# Vivaz 0.5.0

Medido em 27/12/2026, no mesmo PC, com 25 fps e MSAA x2 nos dois programas. Uma rodada de 4 a 5 s por wallpaper, com um programa por vez. Valores em `medicoes-0.5.0.csv`.

A CPU aqui é contada em ciclos exatos (`QueryProcessCycleTime`). As tabelas anteriores usam o tempo de CPU do Windows, que é contado por amostras de cerca de 15,6 ms e varia muito em programas leves: **não compare as porcentagens de CPU entre as duas partes**.

| Wallpaper | Medida | Vivaz 0.5.0 | Wallpaper Engine |
|---|---|---|---|
| Crown of Midnight | GPU | 2,4% | 5,8% |
| | CPU (milhões de ciclos/s) | 168 | 51 |
| | Memória de vídeo | 357 MB | 315 MB |
| Ender Spartan (4K) | GPU | 18,8% | 10,9% |
| | CPU | 171 | 52 |
| | Memória de vídeo | 638 MB | 486 MB |
| [AI Art] Eagle | GPU | 10,0% | 13,7% |
| | CPU | 158 | 50 |
| | Memória de vídeo | 516 MB | 351 MB |
| Pokemon Emerald (vídeo) | GPU | 1,7% | 0,6% |
| | Decodificador | 7,5% | 22,7% |
| | CPU | 242 | 149 |
| | Memória de vídeo | 359 MB | 207 MB |

A opção "light" do Crown estava ligada nos dois. O vídeo foi medido numa compilação imediatamente anterior à final, sem diferença no código de vídeo.

---

# Vivaz 0.6.0

Medido em 27/12/2026, no mesmo PC, com os dois programas em seguida: 25 fps, MSAA x2, um por vez, uma rodada de 5 s por wallpaper. CPU em ciclos exatos. Valores em `medicoes-0.6.0.csv`.

| Wallpaper | GPU: Vivaz / WE | CPU, milhões de ciclos/s: Vivaz / WE | Memória de vídeo: Vivaz / WE |
|---|---|---|---|
| Crown of Midnight | **1,7%** / 5,3% | 160 / **54** | 327 / **315 MB** |
| Ender Spartan (4K) | **9,9%** / 10,6% | 159 / **56** | 606 / **484 MB** |
| [AI Art] Eagle | **8,6%** / 13,6% | 146 / **54** | 491 / **349 MB** |
| Purple Bedroom | **4,5%** / 5,7% | 251 / **100** | 410 / **335 MB** |
| Hacker Room [4K] | 9,1% / **6,0%** | 290 / **92** | 506 / **359 MB** |
| Pokemon Emerald (vídeo) | 1,5% / **0,6%** | 240 / **142** | 349 / **208 MB** |

No vídeo, o decodificador da placa ficou em 8,4% no Vivaz e 22,3% no Wallpaper Engine.

---

# Vivaz 0.6.0, duas rodadas

Medido em 27/12/2026, 25 fps e MSAA x2 nos dois. Rodadas alternadas (WE, Vivaz, WE, Vivaz), 5 s por wallpaper, médias das duas. CPU em ciclos exatos. Valores em `medicoes-0.6.0-duas-rodadas.csv`.

| Wallpaper | GPU: Vivaz / WE | CPU, de um núcleo: Vivaz / WE | RAM: Vivaz / WE | Memória de vídeo: Vivaz / WE |
|---|---|---|---|---|
| Crown of Midnight | **1,7%** / 5,4% | 6,9% / **1,7%** | 192 MB / **104 MB** | 331 MB / **315 MB** |
| Ender Spartan (4K) | **9,6%** / 10,8% | 5,8% / **1,7%** | **194 MB** / 236 MB | 605 MB / **484 MB** |
| [AI Art] Eagle | **8,6%** / 13,8% | 4,4% / **1,7%** | **198 MB** / 238 MB | 488 MB / **349 MB** |
| Purple Bedroom | **4,5%** / 5,7% | 8,3% / **3,2%** | **204 MB** / 276 MB | 400 MB / **300 MB** |
| Hacker Room [4K] | 8,9% / **6,1%** | 9,7% / **3,4%** | **214 MB** / 284 MB | 513 MB / **379 MB** |
| Doom (1350730919) | **3,7%** / 8,1% | 5,0% / **1,8%** | **230 MB** / 374 MB | 553 MB / **334 MB** |
| Pokemon Emerald (vídeo) | 1,5% / **0,6%** | 7,7% / **4,7%** | 304 MB / **171 MB** | 336 MB / **209 MB** |

O decodificador de vídeo do Wallpaper Engine marcou 22,5% numa rodada e 7,1% na outra; o do Vivaz, 8,4% e 8,1%. **As comparações de decodificador das partes anteriores não são confiáveis:** a porcentagem depende da frequência da placa no momento.
