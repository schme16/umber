# Layer folders: a stroke put in a folder (Ctrl+G), a second layer added inside it, then the
# folder's opacity turned down over both, and the folder closed.
# Stills: folders-1-open, folders-1b-mask, folders-2-faded, folders-3-closed.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.6; }
drag 650 450 900 520 25
pause 0.4
key ctrl+g
pause 0.4
cmd "New paint layer"
drag 650 600 900 650 25
pause 0.4
click_text "Folder 1"       # the folder's row
pause 0.5
move 700 850
pause 0.4
shot folders-1-open
click_text "Add mask"       # Add mask, on the folder
pause 0.5
drag 760 380 780 720 30
pause 0.5
key m                # back to painting layers
pause 0.4
move 700 850
pause 0.4
shot folders-1b-mask
drag 1570 504 1350 504 20   # the folder's opacity, to about 30%
pause 0.6
move 700 850
pause 0.4
shot folders-2-faded
click_text "Close the folder"       # the folder's picture closes it
pause 0.5
move 700 850
pause 0.4
shot folders-3-closed
