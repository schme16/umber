# Export to Godot on the built-in cube after a few strokes: the Export panel before and after.
# Run with UMBER_EXPORT_DIR set (a folder picker would open on the real desktop), ideally a
# folder inside a Godot project. Stills: painted, export-panel, exported.
click_text "Cube"
pause 1
drag 540 520 1060 400 60
pause 0.4
key x
# A raised stripe: height and metal as well as colour.
click_text "Metal"
click_text "Height"
drag 800 260 760 780 60
pause 0.6
shot painted
click_text "Export"
pause 0.8
shot export-panel
click_text "Choose folder and export"
pause 3
shot exported
