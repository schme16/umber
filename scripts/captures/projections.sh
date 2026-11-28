# The unwrap methods on one model without UVs: the offer card with More ways, then the UV
# workspace with each method in turn, undone between them so the panel stays put. Run with
# target/models/vase-no-uvs.obj from scripts/make-test-models.py at 1600x1000.
# Stills: offer, planar-picker, then proj-planar, proj-box, proj-cylinder, proj-sphere, proj-auto.
pause 1.5
shot offer
click_text "More ways"
pause 1
click_text "Planar"
pause 0.5
shot planar-picker
# Planar from the view
click_text "Unwrap" 1 1200,700,100000,100000
pause 3
shot proj-planar
key ctrl+z
pause 1
# Box: no axis row, so Unwrap sits higher
click_text "Box"
pause 0.5
click_text "Unwrap" 1 1200,700,100000,100000
pause 3
shot proj-box
key ctrl+z
pause 1
# Cylinder around Y
click_text "Cylinder"
pause 0.5
click_text "Unwrap" 1 1200,700,100000,100000
pause 3
shot proj-cylinder
key ctrl+z
pause 1
# Sphere around Y
click_text "Sphere"
pause 0.5
click_text "Unwrap" 1 1200,700,100000,100000
pause 3
shot proj-sphere
key ctrl+z
pause 1
# Auto, for comparison
click_text "Auto" 1 1200,700,100000,100000
pause 0.5
click_text "Unwrap" 1 1200,700,100000,100000
pause 4
shot proj-auto
