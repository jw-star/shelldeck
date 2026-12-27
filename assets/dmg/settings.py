"""Window layout of the disk image, read by dmgbuild (see scripts/dmg.sh)."""
app = defines["app"]  # noqa: F821 (dmgbuild provides it)

format = "UDZO"
filesystem = "HFS+"
files = [app]
symlinks = {"Applications": "/Applications"}
# No hide_extensions: it tags the app with Finder information, which breaks the signature.

# Finds background@2x.png by itself.
background = "assets/dmg/background.png"
default_view = "icon-view"
window_rect = ((200, 200), (640, 460))
show_toolbar = show_status_bar = show_sidebar = show_pathbar = show_tab_view = False
icon_size = 120
text_size = 13
# The arrow in the background runs between these two.
icon_locations = {"ShellDeck.app": (165, 190), "Applications": (475, 190)}
