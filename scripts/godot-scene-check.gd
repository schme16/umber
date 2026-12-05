# Loads every .tscn in a Godot project's res://drop (Umber's drop-in scenes) and prints, for each
# mesh in it, the material each surface wears and whether its maps and parallax are set.
#   godot --headless --path target/godot-test --import
#   godot --headless --path target/godot-test --script ../../scripts/godot-scene-check.gd
extends SceneTree

func _init() -> void:
	for file in DirAccess.get_files_at("res://drop"):
		if not file.ends_with(".tscn"):
			continue
		var path = "res://drop/" + file
		print(path)
		var scene = load(path).instantiate()
		for node in scene.find_children("*", "MeshInstance3D", true, false):
			var mi: MeshInstance3D = node
			print("  mesh ", mi.name, ": ", mi.mesh.get_surface_count(), " surfaces")
			for s in mi.mesh.get_surface_count():
				var mat = mi.get_surface_override_material(s)
				if mat == null:
					print("    surface ", s, ": no override, wears ", mi.mesh.surface_get_material(s))
					continue
				print("    surface ", s, ": ", mat.get_class(), " \"", mat.resource_name, "\" from ", mat.resource_path)
				print("      albedo ", mat.albedo_texture != null, " orm ", mat.orm_texture != null, " normal ", mat.normal_enabled and mat.normal_texture != null)
				print("      ao ", mat.ao_enabled, " height ", mat.heightmap_enabled and mat.heightmap_texture != null, " scale ", mat.heightmap_scale)
				print("      rim ", mat.rim_enabled, " subsurface ", mat.subsurf_scatter_enabled, " anisotropy ", mat.anisotropy_enabled and mat.anisotropy_flowmap != null)
		scene.free()
	quit()
