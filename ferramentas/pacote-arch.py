#!/usr/bin/env python3
"""Monta o pacote do pacman a partir do binário já compilado (Python 3.14+).
Uso: ferramentas/pacote-arch.py CAMINHO_DO_BINARIO"""
import hashlib, io, sys, tarfile, time
from compression import zstd
from pathlib import Path

root = Path(__file__).resolve().parent.parent
files = {
    "usr/bin/vivaz": (Path(sys.argv[1]).read_bytes(), 0o755),
    "usr/share/applications/vivaz.desktop": ((root / "vivaz.desktop").read_bytes(), 0o644),
    "usr/share/doc/vivaz/README.md": ((root / "README.md").read_bytes(), 0o644),
    "usr/share/licenses/vivaz/LICENSE": ((root / "LICENSE").read_bytes(), 0o644),
}
for size in (16, 24, 32, 48, 64, 128, 256):
    files[f"usr/share/icons/hicolor/{size}x{size}/apps/vivaz.png"] = ((root / f"icones/vivaz-{size}.png").read_bytes(), 0o644)
version, now = "0.7.0-1", int(time.time())
info = [("pkgname", "vivaz"), ("pkgbase", "vivaz"), ("xdata", "pkgtype=pkg"), ("pkgver", version),
        ("pkgdesc", "Papéis de parede animados e interativos para Wayland e X11"), ("url", "local"),
        ("builddate", now), ("packager", "Vivaz"), ("size", sum(len(d) for d, _ in files.values())),
        ("arch", "x86_64"), ("license", "MIT")]
info += [("depend", d) for d in ("glibc>=2.43", "libglvnd", "wayland", "libx11", "libxkbcommon", "fontconfig",
                                 "mpv", "libpulse", "gtk-layer-shell", "webkit2gtk-4.1")]
info += [("optdepend", d) for d in ("steam: wallpapers do Workshop",
                                    "libxkbcommon-x11: interface em sessões X11",
                                    "xdg-desktop-portal: janela para escolher arquivos")]
files = {".PKGINFO": ("".join(f"{k} = {v}\n" for k, v in info).encode(), 0o644), **files}

buf = io.BytesIO()
with tarfile.open(fileobj=buf, mode="w", format=tarfile.PAX_FORMAT) as tar:
    done = set()
    for name, (data, mode) in files.items():
        for d in reversed(Path(name).parents[:-1]):
            if d not in done:
                done.add(d)
                t = tarfile.TarInfo(str(d)); t.type, t.mode, t.mtime = tarfile.DIRTYPE, 0o755, now
                t.uname = t.gname = "root"; tar.addfile(t)
        t = tarfile.TarInfo(name); t.size, t.mode, t.mtime = len(data), mode, now
        t.uname = t.gname = "root"; tar.addfile(t, io.BytesIO(data))
out = root / "dist" / f"vivaz-{version}-x86_64.pkg.tar.zst"
out.parent.mkdir(exist_ok=True)
out.write_bytes(zstd.compress(buf.getvalue(), 19))
print(out.name, f"{out.stat().st_size / 1e6:.1f} MB", hashlib.sha256(out.read_bytes()).hexdigest())
