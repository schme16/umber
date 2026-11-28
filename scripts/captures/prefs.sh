# The Preferences popover under the gear in the top bar, dark then light.
# Stills: prefs-1-dark, prefs-2-light, prefs-3-palette.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
key ctrl+comma
pause 0.6
move 700 700
pause 0.3
shot prefs-1-dark
click_text "Light"       # Light
pause 0.8
move 700 700
pause 0.3
shot prefs-2-light
click_text "Camera…"       # Camera…
pause 0.8
move 700 700
pause 0.3
shot prefs-3-camera
key ctrl+k
pause 0.4
xdotool type --delay 30 "settings"
pause 0.6
shot prefs-4-palette
