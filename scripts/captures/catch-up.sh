# The pen popover with Steady on: Catch up at the end, off to start with. Run with
# UMBER_CONFIG_DIR holding prefs.json {"brush": {"steady": 0.6}}. Still: catchup-popover.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
click_text "Pressure curve"        # the pressure curve in the brush bar
move 900 700
pause 0.6
shot catchup-popover
