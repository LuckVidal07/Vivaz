import QtQuick
import QtQuick.Window
import org.kde.plasma.plasmoid

// Fundo vazio: deixa ver o Vivaz, que desenha atrás da área de trabalho.
WallpaperItem {
    id: root
    readonly property var view: root.Window.window

    function clear() {
        if (!view || view.color.a === 0)
            return;
        // Ao nascer, a janela se declara opaca, e o KWin não desenha nada atrás dela. O Qt só refaz essa
        // conta ao mudar o tamanho enquanto a cor ainda é opaca: com altura zero, não sobra área opaca.
        const height = view.height;
        view.height = 0;
        view.color = "transparent";
        view.height = height;
    }

    onViewChanged: clear()
    Component.onCompleted: clear()
}
