# dmgbuild settings for the macOS disk image; scripts/build-macos-dmg.sh runs
# dmgbuild with them. dmgbuild writes the .DS_Store itself, so the layout
# needs no Finder session and is the same on every build.
#
# Icon positions are icon centres, in points from the top left of the window
# content, and match the art that scripts/installer-art.py draws. The window
# size includes its title bar. Finder on macOS 26 also shows a tab bar, which
# leaves 400 points of content; older Finder shows 440, and the art is that
# tall.

import os.path

app = defines["app"]  # noqa: F821 (dmgbuild provides `defines`)
app_name = os.path.basename(app.rstrip("/"))

format = "ULFO"
filesystem = "HFS+"

files = [app]
symlinks = {"Applications": "/Applications"}
# No hide_extensions: its Finder flag on the bundle fails codesign --strict.

icon = defines["volume_icon"]  # noqa: F821
# dmgbuild joins dmg-background@2x.png with it into one HiDPI TIFF.
background = defines["background"]  # noqa: F821

window_rect = ((200, 160), (660, 468))
default_view = "icon-view"
show_toolbar = False
show_tab_view = False
show_status_bar = False
show_pathbar = False
show_sidebar = False

arrange_by = None
icon_size = 128
text_size = 13
label_pos = "bottom"

icon_locations = {
    app_name: (170, 244),
    "Applications": (490, 244),
}

# Finder shows these when hidden files are visible. They sit to the right of
# the window, out of view.
for i, name in enumerate((".background.tiff", ".VolumeIcon.icns", ".fseventsd", ".Trashes")):
    icon_locations[name] = (900 + 160 * i, 244)
