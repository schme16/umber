# The pen popover with Steady on: Catch up at the end, off to start with. Run with
# UMBER_CONFIG_DIR holding prefs.json {"brush": {"steady": 0.6}}. Still: catchup-popover.
click 763 574        # Sphere on the welcome card
pause 1.5
click 839 278        # Got it, on the first tip
pause 0.3
click 158 130        # the pressure curve in the brush bar
move 900 700
pause 0.6
shot catchup-popover
