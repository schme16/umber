# The undo history list: a few named steps, one undone (dimmed), then going back by a click.
# Stills: history-1-list, history-2-back.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.6; }
drag 650 450 900 520 25
pause 0.4
cmd "New paint layer"
drag 650 600 900 650 25
pause 0.4
drag 700 380 760 700 25
pause 0.4
key ctrl+z
pause 0.4
cmd "Undo history"
move 700 800
pause 0.5
shot history-1-list
click_text "Undo back to here" 3       # Brush on Paint layer 1
pause 0.8
move 700 800
pause 0.4
shot history-2-back
