# Send to Umber (Blender add-on)

Sends the objects you have selected in Blender to Umber. The first send opens them there. Send again after
you change the model and Umber **updates** it instead, moving your paint with it (the same as **Update model…**
in Umber), so you can go back and forth without saving files by hand.

It's MIT licensed, like Umber, and plain Python: nothing to install beyond the add-on itself.

## Install

Blender 4.2 or newer:

1. Make the zip: `cd tools/blender/umber_bridge && zip ../umber_bridge.zip __init__.py blender_manifest.toml LICENSE`
2. In Blender, open **Edit > Preferences > Get Extensions**, open the drop-down at the top right and choose
   **Install from Disk…**, then pick `umber_bridge.zip`. Switch it on if it isn't already.

Blender 3.6 to 4.1: copy the `umber_bridge` folder into Blender's `scripts/addons` folder, then switch on
**Send to Umber** in **Edit > Preferences > Add-ons**.

From a terminal, `blender --command extension install-file -r user_default --enable umber_bridge.zip` does the
same as step 2.

## Use

Select what you want to send, then use **File > Export > Send to Umber**, **Object > Send to Umber**, or the
**Send to Umber** button in the **Umber** tab of the 3D View sidebar (press N).

- Umber isn't running: Blender starts it on your selection. This needs to know where Umber is: put its program in
  the add-on's preferences, or put `umber` on your PATH. If Umber is already running, this isn't needed.
- Umber is running with another model open: the selection opens in Umber (it asks first if you have unsaved work).
- Umber is running with this selection's model open: it's updated. The paint follows it through its UVs, so
  give the model UVs in Blender first. **Ctrl+Z** in Umber puts the old model back.

The selection goes to `umber-bridge/<your .blend's name>.glb` in your temporary folder, the same file every time
for one .blend. That's why the second send is an update. Modifiers are applied by default; the send's options (in
the **Adjust Last Operation** panel) can turn that off.

## How it works

Umber listens in a folder, `bridge/inbox` inside its settings folder (`~/.config/umber` on Linux, `%APPDATA%\Umber`
on Windows, `~/Library/Application Support/Umber` on macOS, or `UMBER_CONFIG_DIR` if you set that). While it's
running, `bridge/umber.pid` holds its process number. A send is a small file in the inbox:

```json
{"file": "/tmp/umber-bridge/Crate.glb", "mode": "auto"}
```

`mode` is `open` (always open it), `update` (update the open model with it) or `auto` (update if that file is the
one open, otherwise open it; the default). Write the file under another name and rename it into the inbox, so
Umber never reads half of it. Anything else can use the same folder, so other programs can send models too.

From a terminal, `umber --send model.glb [--open | --update]` does the same; with no Umber running it starts one
on the file.

## Without the add-on

Umber also watches the file the open model was read from. Save a changed version of it from anywhere (Blender's
own **File > Export > glTF** over the same file, say) and Umber shows **Model changed: Update?** at the bottom of
the window. Tap **Update** to run **Update model…** with it.
