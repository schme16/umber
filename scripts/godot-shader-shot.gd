extends SceneTree
# SHOT_MAT=res://mat/x.tres SHOT_OUT=/abs/out.png [SHOT_TILT=1] godot --path gd -s shot.gd
var frames := 0
func _init() -> void:
	var cam := Camera3D.new()
	cam.projection = Camera3D.PROJECTION_ORTHOGONAL
	cam.size = 1.0
	cam.position = Vector3(0, 0, 2)
	if OS.get_environment("SHOT_TILT") != "":
		cam.projection = Camera3D.PROJECTION_PERSPECTIVE
		cam.fov = 40
		cam.position = Vector3(0.9, 0.0, 1.9)
		cam.look_at_from_position(Vector3(0.9, 0.0, 1.9), Vector3(0, 0, 0))
	root.add_child(cam)
	var m := MeshInstance3D.new()
	var q := QuadMesh.new()
	q.size = Vector2(1, 1)
	m.mesh = q
	m.material_override = load(OS.get_environment("SHOT_MAT"))
	root.add_child(m)
	if OS.get_environment("SHOT_LIT") != "":
		var sun := DirectionalLight3D.new()
		sun.rotation_degrees = Vector3(-30, 40, 0)
		root.add_child(sun)
func _process(_d: float) -> bool:
	frames += 1
	if frames == 12:
		get_root().get_texture().get_image().save_png(OS.get_environment("SHOT_OUT"))
		return true
	return false
