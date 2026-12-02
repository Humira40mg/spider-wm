# 🕷 Spider Window Manager

Un gestionnaire de fenêtres **tiling pour X11, écrit entièrement en Rust**, inspiré de [Qtile](https://github.com/qtile/qtile) et [qtile-extras](https://github.com/elParaguayo/qtile-extras).

Le dépôt contient deux crates :

| Crate | Rôle | Équivalent Qtile |
|---|---|---|
| [`spider-wm`](crates/spider-wm) | le gestionnaire de fenêtres, la config, `spiderctl` | `libqtile` |
| [`spider-extra`](crates/spider-extra) | la bibliothèque de dessin, de **widgets**, de **barre** et de **popups** | `qtile-extras` + `libqtile.widget` |

![Popups, menu et notifications](docs/screenshots/popups.png)

## Fonctionnalités

**Gestion des fenêtres**
- 12 layouts : `columns` (le vrai `Columns` de Qtile : colonnes redimensionnables, `shuffle_left/right` qui crée une colonne au bord, `toggle_split`), `monadtall`, `monadwide`, `max`, `bsp`, `spiral`, `matrix`, `ratiotile`, `verticaltile`, `centermaster`, `floating` (+ alias `tile`). Redimensionnables (`grow_left/right/up/down`, `normalize`, `flip`, `inc_master`…)
- Focus et déplacement **directionnels** comme `lazy.layout.left()` : `left`/`right`/`up`/`down`, `shuffle_left`…, d'après la position réelle des fenêtres (tous layouts, fenêtres flottantes comprises)
- Groupes (espaces de travail) avec règles d'affectation automatique, commandes au premier affichage, échange entre écrans comme dans Qtile
- Multi-écran (RandR, avec repli Xinerama), une barre par écran
- Fenêtres flottantes : déplacement et redimensionnement à la souris (`mod+clic gauche` / `mod+clic droit`), centrage, déplacement au clavier, passage d'un écran à l'autre en glissant
- Plein écran, maximisation, minimisation, urgence (bordure et widget)
- **Scratchpads** (les `DropDown` de Qtile) qui suivent le groupe courant
- **Key chords** / modes (`chord resize`, puis `h`/`l`…, `Échap` pour sortir)
- Tous les noms de touches X11 (`eacute`, `ampersand`, `XF86AudioMute`…) ou directement le caractère (`mod+é`). Les raccourcis `mod+1`…`mod+9` marchent aussi en **AZERTY** (la touche « 1 » donne « & »)
- **Systray** (XEMBED) : widget `systray` dans la barre, ou popup avec la commande `toggle_systray`
- Règles (`rules`) : flottant, groupe, taille, centrage par classe, titre ou type de fenêtre
- EWMH/ICCCM : `_NET_ACTIVE_WINDOW`, `_NET_WM_STATE_FULLSCREEN`, `_NET_CURRENT_DESKTOP`, struts des docks externes (polybar…), `WM_DELETE_WINDOW`, `WM_TAKE_FOCUS`, dialogues et fenêtres transitoires en flottant
- Rechargement de la config à chaud (`mod+ctrl+r`), erreurs affichées en notification sans planter
- `restart` en place qui conserve fenêtres et groupes, y compris après une mise à jour du binaire
- IPC par socket Unix et CLI `spiderctl` (l'équivalent de `qtile cmd-obj`)

**Barre et widgets (`spider-extra`)**
- Barre flottante ou collée, arrondie, avec dégradé ou bordure, en haut ou en bas
- Widgets : `groupbox`, `systray`, `animated_image` (GIF animé, en pause sur batterie si voulu), `window_name`, `tasklist`, `current_layout`, `window_count`, `chord`, `clock` (avec calendrier au clic), `cpu`, `memory`, `battery`, `volume` (molette, mute, popup avec curseur), `net`, `load`, `thermal`, `backlight`, `disk`, `graph` (CPU/RAM/réseau), `analogue_clock`, `image` (PNG, JPEG, WebP, SVG), `launcher`, `script` (n'importe quelle commande shell, exécutée en arrière-plan), `text`, `spacer`, `sep`, `quick_exit`
- **Décorations** façon qtile-extras sur n'importe quel widget : rectangle arrondi, dégradé, contour, soulignement, *powerline* (flèches, arrondis, slashs)
- **Widgets perso** : en TOML (widget `script`) sans recompiler, ou en Rust via le trait `Widget` (`next_poll()` pour les animations)
- Redessin partiel : seul le widget qui change est redessiné et envoyé au serveur X (horloge, GIF…), pas toute la barre

**Popups (`spider-extra::popup`)**
- Toolkit déclaratif : titre, texte (retour à la ligne auto), boutons, rangées de boutons, barre de progression, curseurs **horizontaux ou verticaux**, images (PNG, JPEG, WebP, SVG), séparateur, zone de dessin libre
- Placement empilé, ou **relatif** comme `PopupRelativeLayout` (`Popup::place(x, y, w, h, item)` en fractions)
- **Callbacks Rust** (`on_click`, `on_change`) et éléments nommés modifiables pendant que le popup est ouvert (`set_text`, `set_value`… comme `update_controls`), rafraîchissement périodique (`refresh_every`)
- `hide_on_mouse_leave` : fermeture quand la souris sort
- Coins réellement arrondis (extension SHAPE, sans compositeur)
- Navigation clavier (flèches, Tab, Entrée, Échap) et souris (survol, clic, glisser)
- `Menu` (menus d'alimentation, d'applications…), `Notification` empilées, popups ancrées sous le widget cliqué, délai d'expiration
- Utilisable **depuis le WM**, **depuis un widget**, **depuis un script** (`spiderctl popup-json`) ou **depuis n'importe quel programme Rust**, même sous un autre WM (`run_standalone`)

## Installation

Il faut Rust ≥ 1.88. Aucune bibliothèque système n'est requise : la crate `x11rb` parle directement le protocole X11, et le rendu se fait en Rust pur avec `tiny-skia` et `fontdue`.

```bash
git clone https://github.com/Humira40mg/spider-wm
cd spider-wm
cargo build --release
sudo install -Dm755 target/release/spider-wm target/release/spiderctl -t /usr/local/bin
sudo install -Dm644 spider.desktop /usr/share/xsessions/spider.desktop   # pour GDM/SDDM/LightDM
```

Sans gestionnaire de connexion, ajoute `exec spider-wm` à `~/.xinitrc`.

Pour l'essayer sans quitter ta session actuelle :

```bash
Xephyr :5 -screen 1280x800 &
DISPLAY=:5 target/release/spider-wm
```

## Configuration

```bash
mkdir -p ~/.config/spider
spiderctl default-config > ~/.config/spider/config.toml
spider-wm --check            # valide le fichier sans lancer le WM
```

La config par défaut ([`crates/spider-wm/config/default.toml`](crates/spider-wm/config/default.toml)) est commentée et reprend les raccourcis par défaut de Qtile. Extraits :

```toml
[general]
modkey = "mod4"          # Super
margin = 4               # espace entre les fenêtres

[[keys]]
keys = "mod+Return"
command = "spawn alacritty"

[[groups]]
name = "9"
matches = [{ class = "discord" }]

[[scratchpads]]
name = "term"
command = "alacritty --class spider-scratch"
class = "spider-scratch"

[[bar.widgets]]
type = "script"                       # widget perso sans recompiler
command = "curl -s 'wttr.in/Paris?format=%t'"
interval = 600
on_click = "spawn firefox https://wttr.in/Paris"
decorations = [{ type = "powerline", color = "#313244", shape = "arrow_right" }]
```

Toutes les commandes (`spiderctl commands`) : `spawn`, `kill`, `focus_next`, `shuffle_next`, `swap_master`, `next_layout`, `set_layout`, `grow`, `shrink`, `normalize`, `flip`, `toggle_floating`, `toggle_fullscreen`, `toggle_maximize`, `to_group`, `move_to_group`, `move_and_follow`, `next_group`, `last_group`, `to_screen`, `move_to_screen`, `toggle_scratchpad`, `menu`, `chord`, `toggle_bar`, `notify`, `popup`, `reload`, `restart`, `quit`… Plusieurs commandes s'enchaînent avec ` ; `.

## Écrire ses propres widgets en Rust

Comme la config Python de Qtile, ta config peut être un programme Rust (voir [`examples/custom_config.rs`](crates/spider-wm/examples/custom_config.rs), qui implémente un minuteur Pomodoro dessiné à la main) :

```rust
use spider_extra::widget::{builtin, GroupBox, TextBox, Decorated};
use spider_extra::Color;
use std::time::Duration;

fn main() {
    let cfg = spider_wm::Config::default_config().widgets(|_screen| vec![
        Box::new(GroupBox::default()),
        Box::new(builtin::window_name()),
        // N'importe quelle closure devient un widget :
        Box::new(TextBox::new("uptime").source(Some(Duration::from_secs(60)), |_state| {
            let up = std::fs::read_to_string("/proc/uptime").unwrap_or_default();
            format!("up {}s", up.split('.').next().unwrap_or("?"))
        })),
        Box::new(Decorated::new(builtin::clock("%H:%M")).rect(Color::hex("#89b4fa").unwrap(), 8.0)),
    ]);
    spider_wm::run(cfg).unwrap();
}
```

Pour un contrôle total (dessin, souris, popups), implémente le trait :

```rust
pub trait Widget {
    fn name(&self) -> &str;
    fn length(&mut self, ctx: &DrawCtx) -> Length;            // Fixed(px) ou Stretch
    fn poll(&mut self, state: &WmState) -> bool;              // true = à redessiner
    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx);
    fn click(&mut self, button: u8, x: f32, ctx: &DrawCtx) -> Option<WidgetAction>;
}
```

![Widget personnalisé](docs/screenshots/custom-widget.png)

## Popups

```rust
use spider_extra::popup::{Popup, run_standalone};

let p = Popup::new("backup")
    .width(340)
    .title("Sauvegarde")
    .text("Copie vers le NAS…")
    .progress(0.65)
    .slider("spawn wpctl set-volume @DEFAULT_AUDIO_SINK@ {}%", 0.4)
    .buttons(&[("ok", "OK"), ("cancel", "Annuler")]);
let events = run_standalone(p)?;   // fonctionne même sous un autre WM
```

Depuis un widget, renvoie `WidgetAction::Popup(Box::new(popup))` : elle s'ouvre sous le widget. Depuis un script shell :

```bash
spiderctl notify "Build terminé" "cargo build en 12 s"
spiderctl popup-json '{"title":"Backup","progress":0.6,"position":"bottom_right",
  "buttons":[{"label":"Ouvrir","command":"spawn thunar ~/backup"}]}'
```

![Calendrier](docs/screenshots/calendar.png)

## Architecture

```
crates/
├── spider-extra/         bibliothèque réutilisable
│   ├── draw.rs           canvas (tiny-skia) + texte (fontdue, polices de secours)
│   ├── bar.rs            mise en page et rendu de la barre
│   ├── widget/           trait Widget, widgets intégrés, décorations, spec TOML
│   ├── popup.rs          toolkit de popups, menus, notifications, PopupManager
│   └── x.rs              envoi d'un canvas vers X11, masques SHAPE
└── spider-wm/
    ├── wm.rs             cœur : événements X11, groupes, écrans, focus, EWMH
    ├── layout.rs         layouts (fonctions pures, testées)
    ├── config.rs         config TOML + API Rust
    ├── command.rs        commandes (équivalent de lazy.*)
    ├── keys.rs           parsing des raccourcis, keysyms
    ├── ipc.rs            socket Unix, popups JSON
    └── bin/spiderctl.rs
```

Le cœur suit un principe simple : chaque commande modifie le modèle (clients, groupes, écrans), puis `refresh()` pousse ce modèle vers le serveur X en n'envoyant que ce qui a changé. La boucle principale fait un `poll()` sur la socket X et la socket IPC, et ne se réveille que deux fois par seconde pour les widgets.

## Limites actuelles

Ce qui existe dans Qtile mais pas encore dans Spider :
- **Wayland** : Spider ne fonctionne que sous X11.
- **StatusNotifierItem** (icônes D-Bus des applis récentes) : seul le systray XEMBED est géré.
- **Démon de notifications D-Bus** : les notifications passent par `spiderctl notify` ou l'API Rust. Spider ne remplace pas encore dunst.
- Layouts `Plasma`, `TreeTab`, `Stack`, `Slice`, `Zoomy` : non implémentés (l'interface `Layout::arrange_windows` permet maintenant des layouts qui suivent chaque fenêtre).
- Pas de compositing : opacité et ombres nécessitent un compositeur externe (picom).

## Tests

```bash
cargo test     # layouts, parsing config/touches/commandes, popups, widgets
cargo clippy --all-targets
```

`examples/testwin.rs` est un client X minimal pour tester le WM dans Xvfb ou Xephyr sans vraies applications.

## Licence

MIT
