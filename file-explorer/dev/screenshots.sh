#!/bin/bash
# The manual's pictures: `file-explorer/dev/screenshots.sh [name…]` takes them all, or those named, each in a dark
# and a light scheme, into docs/screenshots/. It needs release builds of file-explorer and of its example `drive`,
# and python3 with numpy and Pillow, ImageMagick, grim, jq and bsdtar.
#
# The window is on the off-screen sway (offscreen.sh), and the program runs in a mount namespace of its own: a
# made-up home is bound over the real one, two made-up volumes are mounted under /run/media, and there is no system
# bus, so that no real folder, volume or file shows, and nothing the script does can reach one.
# Positions are those of a window of 1100 × 700: a picture that comes out wrong after the window's layout changed
# needs its numbers looked at again (they are the x and y of the picture itself).
. "$(dirname "${BASH_SOURCE[0]}")/offscreen.sh"
me=$(getent passwd "$(id -u)" | cut -d: -f6)          # offscreen.sh changed HOME
D="$STATUSBAR_HEADLESS_DIR/manual"                    # the made-up home and what goes with it
O="${OUT:-$PWD/file-explorer/docs/screenshots}"
APP='[app_id="me.olenik.app.file-explorer"]'
X=100 Y=100                                           # where the window is put
DARK=twilight LIGHT=atelier-cave-light                # the schemes of the README's other pictures
SCHEMES=${SCHEMES:-dark light}
case "$D" in /run/user/*/manual) ;; *) echo 'screenshots.sh: not the off-screen folder' >&2; exit 1 ;; esac

drive() { target/release/examples/drive "$@"; }
# The driver's ops for: a point of the picture; a click there with the left or the right button; a key with
# modifiers (1 shift, 4 control, 8 alt) by its evdev code; a text typed on a US keyboard.
at() { echo "m $((X + $1)) $((Y + $2))"; }
click() { echo "$(at "$1" "$2") s 80 d u s ${3:-300}"; }
rclick() { echo "$(at "$1" "$2") s 80 b 273 B 273 s ${3:-400}"; }
key() { [ -n "$2" ] && echo "M $2 s 60 k $1 K $1 s 60 M 0 s ${3:-300}" || echo "k $1 K $1 s ${3:-300}"; }
typed() { python3 - "$1" <<'PY'
import sys
m = {}
for row, start in (("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)):
    for i, c in enumerate(row): m[c] = start + i
for i, c in enumerate("1234567890"): m[c] = 2 + i
m.update({'-': 12, '=': 13, '/': 53, '.': 52, ',': 51, ' ': 57, '\n': 28, '\t': 15, ';': 39})
shifted = {'~': 41, '_': 12, '*': 9, '?': 53, '+': 13}
out = []
for c in sys.argv[1]:
    if c in m: out += ['k', m[c], 'K', m[c]]
    elif c.lower() in m: out += ['M', 1, 'k', m[c.lower()], 'K', m[c.lower()], 'M', 0]
    elif c in shifted: out += ['M', 1, 'k', shifted[c], 'K', shifted[c], 'M', 0]
    out += ['s', 30]
print(' '.join(map(str, out)), 's 300')
PY
}
ESC=1 TAB=15 ENTER=28 SPACE=57 F2=60 F3=61 F5=63 F6=64 F9=67 F11=87 UP=103 LEFT=105 RIGHT=106 DOWN=108 END=107 DEL=111 MENU=127

# ---------------------------------------------------------------------------------------------- the made-up home
pictures() { python3 - "$1" <<'PY'
import numpy as np, sys, os
from PIL import Image, ImageDraw
out = sys.argv[1]
S = [("alfama-morning", (250, 214, 165), (255, 138, 101), (120, 80, 120)), ("belem-tower", (140, 200, 240), (230, 240, 250), (60, 90, 120)),
     ("cabo-da-roca", (90, 160, 210), (200, 230, 240), (40, 90, 80)), ("douro-valley", (255, 200, 120), (250, 150, 90), (90, 110, 60)),
     ("evora-fields", (240, 220, 150), (250, 190, 110), (150, 130, 50)), ("night-ferry", (20, 24, 60), (70, 50, 110), (10, 12, 30)),
     ("porto-bridge", (255, 170, 150), (240, 110, 130), (70, 40, 80)), ("serra-snow", (170, 200, 230), (240, 245, 250), (110, 130, 160)),
     ("sintra-forest", (170, 215, 200), (220, 240, 220), (30, 80, 60)), ("sunset-tagus", (250, 110, 80), (255, 190, 110), (80, 50, 120)),
     ("tram-28", (250, 205, 90), (255, 235, 170), (140, 70, 50)), ("tide-pools", (80, 190, 190), (210, 240, 230), (30, 100, 110))]
for n, (name, a, b, m) in enumerate(S):
    w, h = (1600, 1067) if n % 4 != 2 else (1067, 1600)
    t = np.linspace(0, 1, h)[:, None, None]
    im = Image.fromarray(((np.array(a) * (1 - t) + np.array(b) * t) * np.ones((1, w, 1))).astype('uint8'))
    d = ImageDraw.Draw(im)
    r = np.random.RandomState(n)
    cx, cy, R = int(w * r.uniform(.2, .8)), int(h * r.uniform(.2, .4)), int(w * .06)
    d.ellipse([cx - R, cy - R, cx + R, cy + R], fill=(255, 240, 200))
    for k in range(3):
        base = h * (.62 + .13 * k)
        x = np.linspace(0, w, 9)
        y = base - r.uniform(0, h * .14, 9)
        d.polygon([(0, h)] + list(zip(x, y)) + [(w, h)], fill=tuple(int(v * (1 - .3 * k)) for v in m))
    im.save(f"{out}/{name}.jpg", quality=88)
PY
}
home() {
  rm -rf "$D/pristine"; mkdir -p "$D/pristine" "$D/home" && cd "$D/pristine" || exit 1
  mkdir -p Desktop Documents/{Letters,"Taxes 2026",.drafts} Downloads Music/{Fado,Podcasts} Pictures/{Lisbon/{raw,edited},Screenshots} \
    Videos Projects/{garden/{beds,photos},website/{css,img}} Templates .config/gtk-3.0 .local/share .local/state
  cat >.config/user-dirs.dirs <<'EOF'
XDG_DESKTOP_DIR="$HOME/Desktop"
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_DOCUMENTS_DIR="$HOME/Documents"
XDG_MUSIC_DIR="$HOME/Music"
XDG_PICTURES_DIR="$HOME/Pictures"
XDG_VIDEOS_DIR="$HOME/Videos"
XDG_TEMPLATES_DIR="$HOME/Templates"
EOF
  printf 'file://%s/Projects\nfile://%s/Pictures/Lisbon\nfile://%s/Documents/Taxes%%202026\n' "$me" "$me" "$me" >.config/gtk-3.0/bookmarks
  ln -s "$XDG_STATE_HOME/rustop" .local/state/rustop    # the scheme in use, which the off-screen themed writes

  pictures Pictures/Lisbon
  magick -size 1920x1080 gradient:'#2b3a67-#e8a87c' Pictures/wallpaper.png
  for n in 1 2 3; do magick -size 1280x800 xc:'#20242c' -fill '#3a4150' -draw "rectangle $((n * 90)),$((n * 60)) $((700 + n * 90)),$((420 + n * 60))" "Pictures/Screenshots/screenshot-2026-12-2$n.png"; done
  cat >Pictures/logo.svg <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 120"><rect width="120" height="120" rx="24" fill="#4c6fbf"/>
<circle cx="60" cy="52" r="26" fill="#ffd166"/><path d="M14 96 L44 60 L66 84 L82 70 L106 96 Z" fill="#1f3a5f"/></svg>
EOF
  cd Documents || exit 1
  cat >recipe-bacalhau.txt <<'EOF'
Bacalhau à Brás
===============

For four:

  400 g  salt cod, soaked for a day, the water changed three times
  500 g  potatoes, cut into matchsticks
    2    onions, in thin half rings
    2    cloves of garlic
    6    eggs
         olive oil, parsley, black olives

Fry the potatoes until they are golden and let them drain. Soften the onions and the
garlic in olive oil, add the cod in flakes and stir for a few minutes. Put the potatoes
in, then the beaten eggs, and take the pan off the heat while the eggs are still soft.

Parsley and olives on top. Serve at once.
EOF
  cat >notes.txt <<'EOF'
Lisbon, December

- the 28 tram before nine, or not at all
- bacalhau at the place behind the market
- tickets for Porto: Thursday, 08:39 from Santa Apolónia
- send the pictures to Inês
EOF
  printf '# Garden plan\n\n- north bed: beans, then kale\n- south bed: tomatoes and basil\n- by the wall: the fig\n' >garden-plan.md
  printf '# Travel checklist\n\n- [x] passport\n- [x] tickets\n- [ ] adapter\n- [ ] the recipe for bacalhau\n' >travel-checklist.md
  printf 'month,rent,food,travel\nOct,900,310,40\nNov,900,295,120\nDec,900,340,410\n' >budget-2026.csv
  for f in thesis-draft cv; do magick -size 595x842 xc:white -fill '#333' -draw 'rectangle 60,80 535,84 rectangle 60,120 420,123 rectangle 60,150 500,153 rectangle 60,180 460,183' "$f.pdf"; done
  head -c 48211 /dev/urandom >meeting-minutes.docx; head -c 23810 /dev/urandom >budget-2026.ods; : >.directory
  for f in "To the landlord" "To Inês" "Insurance"; do head -c 14200 /dev/urandom >"Letters/$f.odt"; done
  for f in receipts-q3 receipts-q4 return; do cp cv.pdf "Taxes 2026/$f.pdf"; done
  echo 'half a letter' >.drafts/letter.txt
  cd ../Downloads || exit 1
  bsdtar -a -cf lisbon-photos.zip -C ../Pictures Lisbon; bsdtar -a -cf garden-notes.tar.gz -C ../Documents garden-plan.md notes.txt
  cp ../Documents/cv.pdf ticket-LIS-OPO.pdf; cp ../Documents/cv.pdf manual.pdf; printf '#!/bin/sh\necho hello\n' >setup.sh; chmod +x setup.sh
  truncate -s 1258291200 archlinux-2026.12.01-x86_64.iso; head -c 310000 /dev/urandom >fado-mix.mp3
  cd .. || exit 1
  for f in "01 Lisboa Antiga" "02 Barco Negro" "03 Uma Casa Portuguesa" "04 Estranha Forma de Vida" "05 Gaivota" "06 Povo que Lavas no Rio"; do head -c $((3000000 + ${#f} * 40000)) /dev/urandom >"Music/Fado/$f.flac"; done
  for n in 1 2 3 4; do truncate -s 6442450944 "Videos/lisbon-day-$n.mkv"; done     # nothing in them: a copy still takes seconds
  printf '# Garden\n\nWhat grows where, and when it was sown.\n' >Projects/garden/README.md
  printf 'bed,crop,sown\nnorth,beans,2026-04-12\nsouth,tomatoes,2026-05-03\n' >Projects/garden/beds/2026.csv
  cp Pictures/Lisbon/sintra-forest.jpg Projects/garden/photos/fig.jpg; cp Pictures/Lisbon/evora-fields.jpg Projects/garden/photos/beds.jpg
  printf '<!doctype html>\n<title>Garden</title>\n<link rel="stylesheet" href="css/site.css">\n<h1>The garden</h1>\n' >Projects/website/index.html
  printf 'body { font: 16px/1.5 sans-serif; margin: 3rem auto; max-width: 40rem }\n' >Projects/website/css/site.css
  cp Pictures/logo.svg Projects/website/img/logo.svg; printf 'build:\n\tcp -r css img index.html out/\n' >Projects/website/Makefile
  head -c 14200 /dev/urandom >Templates/Letter.odt; printf '# \n' >Templates/Note.md; printf '#!/bin/sh\n' >Templates/Script.sh
  # The dates: a day a file, so that a list sorted by them, and its groups, have something to show.
  n=0; find . -mindepth 1 -not -path './.config*' -not -path './.local*' | sort | while read -r f; do n=$((n + 1)); touch -h -d "2026-12-$((1 + n * 7 % 27)) $((8 + n % 11)):$((10 + n * 13 % 50))" "$f"; done
  # Recent: what the applications say they used.
  { echo '<?xml version="1.0" encoding="UTF-8"?><xbel version="1.0">'
    n=0; for f in Documents/notes.txt Pictures/Lisbon/douro-valley.jpg Documents/recipe-bacalhau.txt Downloads/ticket-LIS-OPO.pdf Documents/budget-2026.csv \
      Pictures/Lisbon/tram-28.jpg "Music/Fado/05 Gaivota.flac" Projects/garden/README.md Documents/thesis-draft.pdf Projects/website/index.html; do
      n=$((n + 1)); printf '<bookmark href="file://%s/%s" modified="2026-12-%02dT%02d:1%d:00Z"/>\n' "$me" "${f// /%20}" $((31 - n / 2)) $((20 - n)) $((n % 6)); done
    echo '</xbel>'; } >.local/share/recently-used.xbel
  # The two volumes, as they are when the program starts, and the table of mounts that names them.
  mkdir -p "$D/volumes/Backup"/{Documents,Pictures/Lisbon-2025,Music} "$D/volumes/CAMERA/DCIM/100LISBO"
  cp Documents/notes.txt "$D/volumes/Backup/Documents/"; echo 'an older one' >"$D/volumes/Backup/Documents/recipe-bacalhau.txt"
  touch -d '2026-11-02 09:12' "$D/volumes/Backup/Documents/recipe-bacalhau.txt"
  for n in 1 2 3 4 5; do cp Pictures/Lisbon/tram-28.jpg "$D/volumes/CAMERA/DCIM/100LISBO/IMG_041$n.JPG"; done
  printf '%s\n' '30 1 0:30 / / rw,relatime - btrfs /dev/nvme0n1p2 rw' \
    "31 30 0:31 / /run/media/$USER/Backup rw,nosuid,nodev,relatime - ext4 /dev/sda1 rw" \
    "32 30 0:32 / /run/media/$USER/CAMERA rw,nosuid,nodev,relatime - exfat /dev/sdb1 rw" >"$D/mounts"
  cd "$here" || exit 1
}

# ------------------------------------------------------------------------------------------ the program, started
# `start PATH…` puts the home back as it was made, but for the thumbnails, and starts the program there.
start() {
  [ -d "$D/pristine/Projects/garden" ] || home
  chmod -R u+rwx "$D/home" 2>/dev/null
  find "$D/home" -mindepth 1 -maxdepth 1 ! -name .cache -exec rm -rf {} + && cp -a "$D/pristine/." "$D/home/" || exit 1
  cmp -s target/release/file-explorer "$D/file-explorer" || cp target/release/file-explorer "$D/file-explorer" || exit 1   # the home hides the checkout
  $SETUP
  env HOME="$me" XDG_STATE_HOME="$me/.local/state" XDG_CONFIG_HOME="$me/.config" XDG_DATA_HOME="$me/.local/share" XDG_CACHE_HOME="$me/.cache" \
    DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent FILE_EXPLORER_MOUNTS="$D/mounts" \
    unshare -U --map-user="$(id -u)" --map-group="$(id -g)" --keep-caps -m --propagation private sh -c '
      # It has the rights to mount here, and gives them up before the program starts: a folder it may not write to stays one.
      mount --bind "$1" "$HOME" && [ -d "$HOME/Projects/garden" ] && mount -t tmpfs -o mode=755 tmpfs /run/media || exit 1
      for v in Backup CAMERA; do
        mkdir -p "/run/media/$USER/$v" && mount -t tmpfs -o size=16g tmpfs "/run/media/$USER/$v" && cp -a "$2/$v/." "/run/media/$USER/$v/" || exit 1
      done
      cd "$HOME" && shift 2 && exec setpriv --ambient-caps=-all --inh-caps=-all "$@"' sh "$D/home" "$D/volumes" "$D/file-explorer" "$@" >"$D/log" 2>&1 &
  echo $! >"$D/pid"
  sleep 1.5
  swaymsg "$APP floating enable, resize set ${W:-1100} ${H:-700}, move position $X $Y" >/dev/null
  sleep 0.8
}
stop() { kill "$(cat "$D/pid")" 2>/dev/null; sleep 0.4; }

# `take NAME dark|light [WxH+X+Y]` takes the window as it is, or that part of it; `both NAME [WxH+X+Y]` does so in
# the two schemes, one after the other.
take() {
  local r
  r=$(swaymsg -t get_tree | jq -r "[.. | objects | select(.app_id? == \"me.olenik.app.file-explorer\")][0].rect | \"\(.x),\(.y) \(.width)x\(.height)\"")
  grim -g "$r" "$D/shot.png" && magick "$D/shot.png" ${3:+-crop "$3" +repage} -strip -define png:compression-level=9 "$O/$1-$2.png" || exit 1
}
scheme() { local id=$DARK; [ "$1" = light ] && id=$LIGHT; file-explorer/dev/scheme "$id" >/dev/null; sleep 0.9; }
both() { local s; for s in $SCHEMES; do scheme "$s"; take "$1" "$s" "$2"; done; }

# ---------------------------------------------------------------------------------------------------- the pictures
shot_list() {
  start "$me/Pictures/Lisbon"
  drive $(key $F11) $(click 300 224) $(at 1000 560) s 1500
  both list; both devices 184x110+0+440; stop
}

shot_icons() {
  start "$me/Pictures/Lisbon"
  drive $(key 2 4) $(key 13 4) $(click 520 330) $(at 1000 640) s 1500
  both icons; stop
}
shot_columns() {
  start "$me/Pictures/Lisbon"
  drive $(key 4 4) $(click 700 224) $(at 1000 660) s 1500
  both columns; stop
}
shot_quick_look() {
  start "$me/Pictures/Lisbon"
  drive $(click 300 224) $(key $SPACE) $(at 1000 690) s 1200
  both quick-look; stop
}
shot_quick_look_text() {
  start "$me/Documents"
  drive $(typed rec) s 1200 $(key $SPACE) $(at 1000 690) s 1200
  both quick-look-text 1100x420+0+0; stop
}
shot_properties() {
  start "$me/Pictures/Lisbon"
  drive $(click 300 224) $(key $ENTER 8) $(at 1000 690) s 1500
  both properties; stop
}
shot_tabs() {
  start "$me/Pictures/Lisbon" "$me/Documents" "$me/Downloads"
  drive $(rclick 253 25) s 600
  both tabs 645x150+0+0; stop
}
shot_filter() {
  start "$me/Pictures/Lisbon"
  drive $(key 23 4) $(typed 's*.jpg') $(at 1000 640) s 500
  both filter 1100x260+0+0; stop
}
shot_search() {
  start "$me"
  drive $(key 33 4) $(typed bacalhau) $(click 792 25) $(at 1000 640) s 1500
  both search 1100x220+0+0; stop
}
shot_recent() {
  start "$me"
  drive $(click 60 283) $(at 1000 640) s 800
  both recent 1100x370+0+0; stop
}
shot_settings() {
  start "$me"
  drive $(key 51 4) $(at 1000 690) s 800
  both settings 474x514+316+99; stop
}
shot_menu_item() {
  start "$me/Pictures/Lisbon"
  drive $(rclick 300 224) $(at 345 265) s 900
  both menu-item 520x500+180+200; stop
}
shot_menu_archive() {
  start "$me/Downloads"
  drive $(rclick 300 174) s 600
  both menu-archive 520x268+180+40; stop
}
shot_menu_folder() {
  start "$me/Pictures/Lisbon"
  drive $(rclick 500 520) $(at 560 285) s 900
  both menu-folder 520x330+400+220; stop
}
shot_menu_more() {
  start "$me/Pictures/Lisbon"
  drive $(click 1074 25) $(at 900 288) s 900
  both menu-more 480x570+620+0; stop
}
shot_groups() {
  start "$me/Documents"
  drive $(click 1074 25) $(at 900 312) s 500 $(click 768 336) $(at 1000 640) s 600
  both groups 1100x580+0+0; stop
}
shot_hidden() {
  start "$me/Documents"
  drive $(key 35 4) $(at 1000 640) s 600
  both hidden 1100x450+0+0; stop
}
shot_trash() {
  start "$me/Documents"
  drive $(typed bud) s 1100 $(key $DEL 0 900) $(typed mee) s 1100 $(key $DEL 0 900) $(typed let) s 1100 $(key $DEL 0 900) $(click 60 310) $(click 300 137) $(at 1000 640) s 900
  both trash 1100x260+0+0
  drive $(click 328 73) $(at 1000 690) s 800
  both empty-trash 474x132+316+286; stop
}
shot_rename() {
  start "$me/Documents"
  drive $(typed not) s 1100 $(key $F2) $(at 1000 640) s 500
  both rename 1100x390+0+0
  drive $(key 30 4) $(typed cv.pdf) $(key $ENTER) s 600
  both rename-refused 1100x390+0+0; stop
}
shot_rename_several() {
  start "$me/Pictures/Lisbon"
  drive $(click 300 143) M 1 $(click 300 197) M 0 $(key $F2) s 500 $(click 400 306) $(typed -) $(click 700 306) $(typed _) $(at 1000 690) s 800
  both rename-several 630x296+236+204; stop
}
shot_compress() {
  start "$me/Pictures/Lisbon"
  drive $(click 300 143) M 1 $(click 300 197) M 0 $(rclick 300 170) $(click 345 505) $(at 1000 690) s 800
  both compress 474x204+316+250; stop
}
shot_delete() {
  start "$me/Pictures/Lisbon"
  drive $(click 300 143) M 1 $(click 300 197) M 0 $(key $DEL 1) $(at 1000 690) s 800
  both delete 474x132+316+286; stop
}
shot_conflict() {
  start "$me/Documents"
  drive $(typed rec) s 1100 $(key 46 4) $(key 38 4) $(typed "/run/media/$USER/Backup/Documents
") s 600 $(key 47 4) $(at 1000 690) s 1200
  both conflict 474x176+316+264; stop
}
read_only() { chmod 555 "$D/home/Documents/Taxes 2026"; }
shot_error() {
  SETUP=read_only start "$me/Documents"
  drive $(typed cv) s 1100 $(key 46 4) $(typed tax) s 1100 $(key 47 4) $(at 1000 690) s 1200
  both error 474x156+316+274
  drive $(click 647 396) $(at 1000 560) s 900
  both left-out 1100x90+0+610; stop
}
shot_location() {
  start "$me"
  drive $(key 38 4) $(typed '~/P') $(key $TAB) $(at 1000 640) s 600
  both location-field 645x130+0+0
  stop; start "$me/Pictures/Lisbon"
  drive $(click 171 25) s 600
  both location-folders 645x270+0+0; stop
}
shot_history() {
  start "$me/Pictures/Lisbon"
  drive $(click 220 25) $(click 137 25) $(click 60 148) $(rclick 26 25) s 600
  both history 645x150+0+0; stop
}
shot_sidebar_menu() {
  start "$me"
  drive $(rclick 60 397) s 600
  both sidebar-menu 420x260+0+320; stop
}
shot_narrow() {
  W=600 H=500 start "$me/Pictures/Lisbon"
  both narrow; stop
}
shot_select_matching() {
  start "$me/Pictures/Lisbon"
  drive $(rclick 500 520) $(click 560 377) s 400 $(typed "s*.jpg") $(at 1000 690) s 400
  both select-matching 474x172+316+268; stop
}
shot_drag() {
  H=520 start "$me/Pictures/Lisbon"
  drive $(at 300 440) d $(echo "l $((X + 260)) $((Y + 400)) 15 l $((X + 80)) $((Y + 372)) 20") s 6000 u &
  sleep 2.2; both drag; wait $!; stop
}
shot_list_columns() {
  start "$me/Documents"
  drive $(rclick 500 60) s 600
  both list-columns 916x230+184+0; stop
}
shot_undo() {     # what the status row says goes after two seconds: each scheme has a run of its own
  local s
  for s in $SCHEMES; do
    scheme "$s"; start "$me/Documents"
    drive $(typed not) s 1100 $(key $F2) $(typed lisbon) $(key $ENTER) $(at 1000 560) s 500
    take undo "$s" 1100x60+0+640; stop
  done
}
shot_split() {    # the copy writes 3 GB a second into memory: each scheme has a run of its own, stopped at once
  local s
  for s in $SCHEMES; do
    scheme "$s"; start "$me/Videos"
    drive $(key $F3) $(key 38 4) $(typed "/run/media/$USER/Backup
") s 600 $(key $F6) $(key 30 4) $(key 46 4) $(key $F6) $(key 47 4 100) $(at 500 600) s 300
    take split "$s"; stop
  done
}
unreadable() { chmod 000 "$D/home/Documents/.drafts"; }
shot_unreadable() {
  SETUP=unreadable start "$me/Documents/.drafts"
  both unreadable 1100x420+0+0; stop
}

all="list icons columns split quick_look quick_look_text properties tabs history location sidebar_menu narrow list_columns groups hidden unreadable filter search recent menu_item menu_archive menu_folder menu_more select_matching rename rename_several undo compress delete conflict error drag trash settings"
for s in ${@:-$all}; do "shot_$s" || exit 1; done
