# Send to Umber: sends the selected objects from Blender to Umber as a glTF, and opens them
# there, or (when that model is already open in Umber) updates it with your paint kept.
#
# MIT License. Copyright (c) 2026 Shane Gadsby. See LICENSE in this folder.
#
# How it talks to Umber: the selection is exported to a .glb in your temporary folder (the same
# file each time for one .blend, so the next send is an update of the last). If Umber is
# running, a small JSON note naming the file is left in its bridge folder
# (<Umber's config folder>/bridge/inbox) and Umber picks it up at once; if it isn't, Blender
# starts Umber on the file.

bl_info = {
    "name": "Send to Umber",
    "author": "Shane Gadsby",
    "version": (1, 0, 0),
    "blender": (3, 6, 0),
    "location": "File > Export, Object menu, and the Umber tab of the 3D View sidebar",
    "description": "Send the selected objects to Umber, opening them or updating the open model",
    "category": "Import-Export",
}

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

import bpy
from bpy.props import BoolProperty, StringProperty
from bpy.types import AddonPreferences, Operator, Panel


# ---------------------------------------------------------------- finding Umber


def config_folder():
    """Where Umber keeps its settings: the same place its own code looks."""
    override = os.environ.get("UMBER_CONFIG_DIR")
    if override:
        return override
    if sys.platform == "win32":
        base = os.environ.get("APPDATA")
        return os.path.join(base, "Umber") if base else None
    if sys.platform == "darwin":
        return os.path.join(os.path.expanduser("~"), "Library", "Application Support", "Umber")
    base = os.environ.get("XDG_CONFIG_HOME")
    if not base or not os.path.isabs(base):
        base = os.path.join(os.path.expanduser("~"), ".config")
    return os.path.join(base, "umber")


def bridge_folder(prefs=None):
    if prefs is not None and prefs.bridge_folder:
        return bpy.path.abspath(prefs.bridge_folder)
    base = config_folder()
    return os.path.join(base, "bridge") if base else None


def process_alive(pid):
    if sys.platform.startswith("linux"):
        return os.path.exists("/proc/%d" % pid)
    if sys.platform == "win32":
        # Nothing cheap to ask; assume a note left in the inbox gets answered.
        return True
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def umber_running(folder):
    """Whether an Umber is running that watches `folder`."""
    try:
        with open(os.path.join(folder, "umber.pid")) as f:
            return process_alive(int(f.read().strip()))
    except (OSError, ValueError):
        return False


def find_executable(prefs):
    if prefs.executable:
        path = bpy.path.abspath(prefs.executable)
        if os.path.isfile(path):
            return path
    return shutil.which("umber")


def leave_note(folder, path):
    """Drop a note for the running Umber: which file, and to update it if it's the open model."""
    inbox = os.path.join(folder, "inbox")
    os.makedirs(inbox, exist_ok=True)
    name = "%013d-blender-%d" % (int(time.time() * 1000), os.getpid())
    tmp = os.path.join(inbox, name + ".tmp")
    with open(tmp, "w") as f:
        json.dump({"file": os.path.abspath(path), "mode": "auto"}, f)
    # Renamed once whole, so Umber never reads half a note.
    os.replace(tmp, os.path.join(inbox, name + ".json"))


def start_umber(exe, path):
    kwargs = {}
    if sys.platform == "win32":
        kwargs["creationflags"] = 0x00000008 | 0x00000200  # detached, own process group
    else:
        kwargs["start_new_session"] = True
    subprocess.Popen([exe, path], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, **kwargs)


# ---------------------------------------------------------------- preferences


class UmberBridgePreferences(AddonPreferences):
    bl_idname = __package__ or __name__

    executable: StringProperty(
        name="Umber",
        description="Umber's program, used to start it when it isn't running. Left empty, Blender looks for 'umber' on your PATH",
        subtype="FILE_PATH",
        default="",
    )
    bridge_folder: StringProperty(
        name="Bridge folder",
        description="Where a running Umber listens. Leave empty unless Umber was started with its own UMBER_CONFIG_DIR",
        subtype="DIR_PATH",
        default="",
    )

    def draw(self, context):
        col = self.layout.column()
        col.prop(self, "executable")
        col.prop(self, "bridge_folder")
        col.label(text="Umber is found running by its bridge folder, so Send works without the program's location set.", icon="INFO")


def preferences(context):
    entry = context.preferences.addons.get(__package__ or __name__)
    return entry.preferences if entry else None


# ---------------------------------------------------------------- the send


def export_path(context):
    """One file per .blend, so sending again updates what was sent before."""
    stem = bpy.path.display_name_from_filepath(bpy.data.filepath) if bpy.data.filepath else ""
    if not stem:
        active = context.active_object
        stem = active.name if active else "blender-selection"
    safe = "".join(c if c.isalnum() or c in "-_ " else "_" for c in stem).strip() or "blender-selection"
    folder = os.path.join(tempfile.gettempdir(), "umber-bridge")
    os.makedirs(folder, exist_ok=True)
    return os.path.join(folder, safe + ".glb")


class UMBER_OT_send(Operator):
    """Export the selected objects as a glTF and open them in Umber, or update the model already open there"""

    bl_idname = "umber.send"
    bl_label = "Send to Umber"
    bl_options = {"REGISTER"}

    apply_modifiers: BoolProperty(
        name="Apply modifiers",
        description="Send the objects as they look in the viewport, with their modifiers applied",
        default=True,
    )

    @classmethod
    def poll(cls, context):
        return bool(context.selected_objects)

    def execute(self, context):
        prefs = preferences(context)
        path = export_path(context)
        try:
            bpy.ops.export_scene.gltf(
                filepath=path,
                export_format="GLB",
                use_selection=True,
                export_apply=self.apply_modifiers,
                export_yup=True,
            )
        except Exception as e:  # the glTF exporter reports its own problems
            self.report({"ERROR"}, "Couldn't export the selection: %s" % e)
            return {"CANCELLED"}

        folder = bridge_folder(prefs)
        if folder and umber_running(folder):
            leave_note(folder, path)
            self.report({"INFO"}, "Sent to Umber")
            return {"FINISHED"}
        exe = find_executable(prefs) if prefs else shutil.which("umber")
        if not exe:
            self.report({"WARNING"}, "Exported %s, but Umber isn't running and its location isn't set (Preferences > Add-ons > Send to Umber)" % path)
            return {"CANCELLED"}
        try:
            start_umber(exe, path)
        except OSError as e:
            self.report({"ERROR"}, "Couldn't start Umber: %s" % e)
            return {"CANCELLED"}
        self.report({"INFO"}, "Started Umber with the selection")
        return {"FINISHED"}


class UMBER_PT_panel(Panel):
    bl_label = "Send to Umber"
    bl_idname = "UMBER_PT_panel"
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Umber"

    def draw(self, context):
        col = self.layout.column()
        col.operator(UMBER_OT_send.bl_idname, icon="EXPORT")
        col.label(text="Sends the selection. Send again after an edit to update it in Umber.")


def menu_entry(self, context):
    self.layout.operator(UMBER_OT_send.bl_idname, text="Send to Umber", icon="EXPORT")


classes = (UmberBridgePreferences, UMBER_OT_send, UMBER_PT_panel)


def register():
    for c in classes:
        bpy.utils.register_class(c)
    bpy.types.TOPBAR_MT_file_export.append(menu_entry)
    bpy.types.VIEW3D_MT_object.append(menu_entry)


def unregister():
    bpy.types.VIEW3D_MT_object.remove(menu_entry)
    bpy.types.TOPBAR_MT_file_export.remove(menu_entry)
    for c in reversed(classes):
        bpy.utils.unregister_class(c)
