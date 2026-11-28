# The material graph's Image, Transform 2D and Gradient map nodes: a brick picture (set with
# UMBER_GRAPH_IMAGE) read in, repeated and slid by Transform 2D, and a noise run through a
# gradient map of three stops.
#   UMBER_GRAPH_IMAGE=bricks.jpg BIN=target/release/umber scripts/capture.sh scripts/captures/graph-nodes.sh
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"
pal "Materials workspace"
pause 1
move 700 650
shot nodes-1
click_text "Build your own…"       # Build your own...
pause 1.5
move 700 700
shot nodes-2
click_text "Add node"         # Add node
pause 0.8
shot nodes-3-menu
click_text "Image"        # Image: the picture is read in
pause 1
click_text "Add node"
pause 0.6
click_text "Transform 2D"        # Transform 2D
pause 0.6
click_text "Add node"
pause 0.6
click_text "Gradient map"        # Gradient map
pause 0.6
click_text "Tidy up"         # Tidy up
pause 1
move 900 760
shot nodes-4-added
drag 178 781 700 520 20    # Transform 2D up into the empty space
pause 0.4
drag 178 617 438 700 20    # and the Image node beside it
pause 0.6
drag 556 726 648 546 20    # the picture into Transform 2D
pause 0.4
drag 818 570 831 187 25    # Transform 2D into the material's colour
pause 1
move 1000 860
shot nodes-5-wired
shot nodes-5b-bricks
click_text "Add node"         # Add node: a gradient map
pause 0.6
click_text "Gradient map"
pause 0.8
move 1000 860
shot nodes-6-added
drag 280 501 1080 601 20   # the gradient map out to the right
pause 0.4
drag 531 500 1028 628 20   # the noise's levels into it
pause 0.4
drag 1198 651 831 187 25   # and it into the material's colour
pause 1
move 1000 860
shot nodes-7-gradient
