# Dark and light interface side by side: the same views before and after switching to the light
# (Parchment) palette from the command palette. Stills: theme-{dark,light}-{welcome,paint,palette,materials,uv,sheet,colour,blend,tooltip,wheel}.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.6; }
views() {
    key ctrl+k; pause 0.4; xdotool type --delay 30 "Paint workspace"; pause 0.5; key Return; pause 0.8
    move 1500 900; pause 0.5; shot theme-$1-paint
    pal "light"; shot theme-$1-palette; key Escape; pause 0.4
    key ctrl+k; pause 0.4; xdotool type --delay 30 "Materials workspace"; pause 0.5; key Return; pause 1.5
    move 1500 900; pause 0.5; shot theme-$1-materials
    key ctrl+k; pause 0.4; xdotool type --delay 30 "UV workspace"; pause 0.5; key Return; pause 1
    move 1500 900; pause 0.5; shot theme-$1-uv
    key question; pause 0.6; shot theme-$1-sheet; key Escape; pause 0.4
    key ctrl+k; pause 0.4; xdotool type --delay 30 "Paint workspace"; pause 0.5; key Return; pause 0.8
    rail_colour; pause 0.6; shot theme-$1-colour; key Escape; click 1100 800; pause 0.4
    click_text "Normal" 1 1250,0,100000,100000; pause 0.6; shot theme-$1-blend; key Escape; pause 0.4
    move 47 146; pause 1.5; shot theme-$1-tooltip
    move 800 600; key q; pause 0.6; shot theme-$1-wheel; key Escape; pause 0.4
}
move 1 1
pause 1
shot theme-dark-welcome
click_text "Sphere"
pause 2
drag 700 450 900 520 25
pause 0.5
views dark
pal "Interface: light"; key Return; pause 1
views light
