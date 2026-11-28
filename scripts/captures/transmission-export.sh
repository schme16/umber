# Export a glass sphere to Godot: the same steps as transmission-sphere, then the Export tab and
# its button. Run with UMBER_EXPORT_DIR set (a folder picker would open on the real desktop),
# ideally a folder inside a Godot project. Stills: transmission-exported.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
cmd "Paint transmission"
click 763 134        # the Effects chip
pause 0.6
click 799 453        # Water
pause 0.4
click 1150 860       # empty background: closes the popover
pause 0.5
rail_tool Fill         # the fill tool
click 800 525
pause 1
click 898 26         # Export
pause 0.5
click_text "Got it" 848 166        # Got it, on the export tip
pause 0.8
click 1418 799
pause 3
shot transmission-exported
