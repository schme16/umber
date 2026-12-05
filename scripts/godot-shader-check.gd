extends SceneTree
# Copy into a Godot project beside a models/ folder and run with -s: draws every .tres there
# on a quad for a few frames, so the shaders compile (or print SHADER ERROR).
var frames := 0
func _init():
	var cam := Camera3D.new()
	cam.position = Vector3(0, 0, 3)
	root.add_child(cam)
	var d := DirAccess.open("res://models")
	var x := -4.0
	for f in d.get_files():
		if f.ends_with(".tres"):
			var m := MeshInstance3D.new()
			m.mesh = QuadMesh.new()
			m.material_override = load("res://models/" + f)
			m.position = Vector3(x, 0, 0)
			x += 1.1
			root.add_child(m)
			print("drawing ", f)
func _process(_d):
	frames += 1
	return frames > 10
