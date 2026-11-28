import bpy, sys, os
# A crate made headlessly and sent with the Send to Umber add-on; scripts/captures/blender-send.sh drives it.
# usage: blender -b --python blender-send.py -- [scale] [export-only]
args = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
scale = float(args[0]) if args else 1.0
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.mesh.primitive_cube_add(size=1.0)
cube = bpy.context.active_object
cube.name = "Crate"
cube.scale = (scale, 1.0, 1.0)
bpy.ops.object.mode_set(mode="OBJECT")
bpy.ops.object.shade_smooth()
# UVs, since Update model finds paint through them.
bpy.ops.object.mode_set(mode="EDIT")
bpy.ops.mesh.select_all(action="SELECT")
bpy.ops.uv.smart_project()
bpy.ops.object.mode_set(mode="OBJECT")
cube.select_set(True)
bpy.ops.preferences.addon_enable(module="bl_ext.user_default.umber_bridge")
print("addon operator:", hasattr(bpy.ops.umber, "send"))
if "export-only" in args:
    # As if it were saved from Blender's own File > Export, with no send: Umber's file watch should notice.
    import tempfile
    bpy.ops.export_scene.gltf(filepath=os.path.join(tempfile.gettempdir(), 'umber-bridge', 'Crate.glb'), export_format='GLB', use_selection=True)
else:
    print(bpy.ops.umber.send())
