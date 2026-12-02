extends Node
## An opt-in bridge node. Configure with game hooks and call begin_tick and
## end_tick around the existing simulation. Never include in a release export.

const ACTIONS := ["left", "right", "up", "down", "interact", "idle"]
const MAX_TEXT := 32768
const MAX_PNG := 2097152

var _socket: WebSocketPeer
var _runtime_id: String
var _project_id: String
var _build_id: String
var _role: String
var _url: String
var _token: String
var _hooks: Dictionary
var _viewport: Viewport
var _negotiated: Array = []
var _advertised: Array = []
var _next_connect := 0
var _connect_deadline := 0
var _retry_ms := 250
var _heartbeat := 0
var _registered := false
var _stopped := false
var _frame := 0
var _input: Dictionary = {}
var _capture: Dictionary = {}
var _logs: Array[Dictionary] = []
var _log_sequence := 0

func configure(options: Dictionary) -> bool:
	if not OS.is_debug_build() or not options.get("development", false):
		return false
	_url = options.get("url", "")
	_token = options.get("token", "")
	var endpoint := RegEx.new()
	endpoint.compile("^ws://(127\\.0\\.0\\.1|localhost|\\[::1\\]):[0-9]{1,5}/runtime$")
	if not endpoint.search(_url) or _token.length() < 32 or _token.length() > 128:
		return false
	_project_id = options.get("project_id", "")
	_build_id = options.get("build_id", "")
	_role = options.get("role", "game")
	_runtime_id = options.get("runtime_id", "")
	if _runtime_id.is_empty():
		_runtime_id = Crypto.new().generate_random_bytes(16).hex_encode()
	_hooks = options.get("hooks", {})
	_viewport = options.get("viewport")
	for name in ["state", "entities", "input", "reset", "metrics", "logs", "seed"]:
		if _hooks.get(name):
			_advertised.append(name)
	if is_instance_valid(_viewport) and DisplayServer.get_name() != "headless":
		_advertised.append("screenshot")
		RenderingServer.frame_post_draw.connect(_after_render)
	return true

func _process(_delta: float) -> void:
	if _stopped:
		return
	var now := Time.get_ticks_msec()
	if not _socket:
		if now >= _next_connect:
			_connect(now)
		return
	_socket.poll()
	match _socket.get_ready_state():
		WebSocketPeer.STATE_OPEN:
			if not _registered:
				_registered = true
				_send({"type": "register", "version": 1, "token": _token,
					"runtime_id": _runtime_id, "project_id": _project_id, "engine": "godot",
					"build_id": _build_id, "role": _role, "capabilities": _advertised})
			for packet in range(mini(16, _socket.get_available_packet_count())):
				var payload := _socket.get_packet()
				if not _socket.was_string_packet() or payload.size() > MAX_TEXT:
					_disconnect()
					return
				var message: Variant = JSON.parse_string(payload.get_string_from_utf8())
				if not message is Dictionary:
					_disconnect()
					return
				_receive(message)
				if not _socket:
					return
			if _heartbeat != 0 and now >= _heartbeat:
				_send({"type": "heartbeat"})
				_heartbeat = now + 3000
		WebSocketPeer.STATE_CLOSED:
			_disconnect()
		WebSocketPeer.STATE_CONNECTING:
			if now >= _connect_deadline:
				_disconnect()
		WebSocketPeer.STATE_CLOSING:
			_input.clear()
			_capture.clear()

func _connect(now: int) -> void:
	_socket = WebSocketPeer.new()
	_socket.inbound_buffer_size = 65536
	_socket.outbound_buffer_size = 4194304
	_socket.max_queued_packets = 32
	_connect_deadline = now + 5000
	if _socket.connect_to_url(_url) != OK:
		_disconnect()

func _disconnect() -> void:
	_input.clear()
	_capture.clear()
	_negotiated.clear()
	_registered = false
	_heartbeat = 0
	_socket = null
	_next_connect = Time.get_ticks_msec() + _retry_ms
	_retry_ms = mini(_retry_ms * 2, 4000)

func _exit_tree() -> void:
	if _socket:
		_socket.close()
	_disconnect()

func _receive(message: Dictionary) -> void:
	match message.get("type"):
		"registered":
			if message.get("version") != 1 or message.get("runtime_id") != _runtime_id or not message.get("capabilities") is Array:
				_disconnect()
				return
			_negotiated = message.capabilities
			_retry_ms = 250
			_heartbeat = Time.get_ticks_msec() + 3000
		"error":
			_stopped = message.get("error", {}).get("code") != "busy"
			_disconnect()
		"cancel":
			if _input.get("id") == message.get("id"):
				_input.clear()
			if _capture.get("id") == message.get("id"):
				_capture.clear()
		"request":
			var id: Variant = message.get("id")
			var duration: Variant = message.get("timeout_ms")
			var command: Variant = message.get("command")
			if not id is String or not _bounded(duration, 1, 12000) or not command is Dictionary:
				_disconnect()
				return
			_command(id, Time.get_ticks_msec() + int(duration), command)
		_:
			_disconnect()

func _command(id: String, deadline: int, command: Dictionary) -> void:
	var operation: Variant = command.get("operation")
	if operation not in _negotiated or operation not in _advertised:
		_error(id, "unsupported_capability", "capability was not negotiated")
		return
	if not _input.is_empty() or not _capture.is_empty():
		_error(id, "busy", "another operation is in progress")
		return
	match operation:
		"state":
			_ok(id, operation, {"timestamp_ms": _now(), "frame": _frame, "fields": _hooks.state.call()})
		"entities":
			_entities(id, command)
		"screenshot":
			if _bounded(command.get("max_width"), 1, 2048) and _bounded(command.get("max_height"), 1, 2048):
				_capture = {"id": id, "deadline": deadline, "width": command.max_width, "height": command.max_height}
			else:
				_error(id, "invalid_argument", "invalid capture size")
		"input":
			_start_input(id, deadline, command.get("steps"))
		"reset":
			_hooks.reset.call()
			_ok(id, operation, {"frame": _frame})
		"seed":
			if not _bounded(command.get("seed"), 0, 4294967295):
				_error(id, "invalid_argument", "invalid random seed")
				return
			_hooks.seed.call(int(command.seed))
			_ok(id, operation, {"frame": _frame, "seed": int(command.seed)})
		"metrics":
			_ok(id, operation, {"timestamp_ms": _now(), "frame": _frame, "samples": _hooks.metrics.call()})
		"logs":
			_read_logs(id, command.get("after"), command.get("limit"))

func _entities(id: String, command: Dictionary) -> void:
	if not _bounded(command.get("offset"), 0, 100000) or not _bounded(command.get("limit"), 1, 100):
		_error(id, "invalid_argument", "invalid entity pagination")
		return
	var entities: Array = []
	var within: Variant = command.get("within")
	for item: Dictionary in _hooks.entities.call():
		if command.get("component") != null and command.component not in item.components:
			continue
		if command.get("entity_id") != null and command.entity_id != item.id:
			continue
		if within != null:
			var p: Array = item.world_position
			if p[0] < within.min[0] or p[0] > within.max[0] or p[1] < within.min[1] or p[1] > within.max[1] or p[2] < within.min[2] or p[2] > within.max[2]:
				continue
		entities.append(item)
	var end := int(command.offset) + int(command.limit)
	_ok(id, "entities", {"timestamp_ms": _now(), "coordinate_system": _hooks.get("coordinate_system", "right_handed_y_up"),
		"unit": _hooks.get("unit", "world_unit"), "entities": entities.slice(int(command.offset), end),
		"next_offset": end if end < entities.size() else null})

func _start_input(id: String, deadline: int, value: Variant) -> void:
	if not value is Array or value.is_empty() or value.size() > 32:
		_error(id, "invalid_argument", "invalid input length")
		return
	var total := 0
	for step in value:
		if not step is Dictionary or step.get("action") not in ACTIONS or not _bounded(step.get("frames"), 1, 120):
			_error(id, "invalid_argument", "invalid input step")
			return
		total += int(step.frames)
	if total > 300:
		_error(id, "invalid_argument", "input duration is too long")
		return
	_input = {"id": id, "deadline": deadline, "steps": value, "index": 0, "remaining": int(value[0].frames), "processed": 0}

## Returns "" for local input, or an explicit synthetic action, including idle.
func begin_tick() -> String:
	if not _input.is_empty() and Time.get_ticks_msec() >= _input.deadline:
		_error(_input.id, "timeout", "input ran out of time")
		_input.clear()
	if _input.is_empty():
		return ""
	return _input.steps[_input.index].action

func end_tick() -> void:
	_frame += 1
	if _input.is_empty():
		return
	_input.processed += 1
	_input.remaining -= 1
	if _input.remaining == 0:
		_input.index += 1
		if _input.index == _input.steps.size():
			_ok(_input.id, "input", {"frames": _input.processed, "end_frame": _frame})
			_input.clear()
		else:
			_input.remaining = int(_input.steps[_input.index].frames)

func _after_render() -> void:
	if _capture.is_empty():
		return
	var request := _capture
	_capture = {}
	if Time.get_ticks_msec() >= request.deadline:
		_error(request.id, "timeout", "capture deadline elapsed")
		return
	var image := _viewport.get_texture().get_image()
	if not image or image.is_empty():
		_error(request.id, "runtime", "rendered viewport unavailable")
		return
	var scale_factor := minf(1.0, minf(float(request.width) / image.get_width(), float(request.height) / image.get_height()))
	if scale_factor < 1.0:
		image.resize(maxi(1, floori(image.get_width() * scale_factor)), maxi(1, floori(image.get_height() * scale_factor)), Image.INTERPOLATE_BILINEAR)
	var png := image.save_png_to_buffer()
	if png.is_empty() or png.size() > MAX_PNG:
		_error(request.id, "runtime", "screenshot exceeds PNG limit")
		return
	_ok(request.id, "screenshot", {"timestamp_ms": _now(), "frame": _frame, "width": image.get_width(),
		"height": image.get_height(), "png_base64": Marshalls.raw_to_base64(png)})

func log_event(level: String, message: String) -> void:
	if _hooks.get("logs") and level in ["info", "warn", "error"]:
		_log_sequence += 1
		_logs.append({"sequence": _log_sequence, "timestamp_ms": _now(), "level": level, "message": message.left(400)})
		if _logs.size() > 100:
			_logs.pop_front()

func _read_logs(id: String, after: Variant, limit: Variant) -> void:
	if not _bounded(after, 0, 9007199254740991) or not _bounded(limit, 1, 100):
		_error(id, "invalid_argument", "invalid log cursor or limit")
		return
	var entries: Array[Dictionary] = []
	var cursor := int(after)
	for entry in _logs:
		if entry.sequence > after:
			entries.append(entry)
			cursor = entry.sequence
			if entries.size() == int(limit):
				break
	_ok(id, "logs", {"entries": entries, "next_after": cursor})

func _ok(id: String, kind: String, value: Dictionary) -> void:
	_send({"type": "response", "id": id, "response": {"status": "ok", "data": {"kind": kind, "value": value}}})

func _error(id: String, code: String, message: String) -> void:
	_send({"type": "response", "id": id, "response": {"status": "error", "error": {"code": code, "message": message}}})

func _send(message: Dictionary) -> void:
	if _socket and _socket.get_ready_state() == WebSocketPeer.STATE_OPEN:
		if _socket.send_text(JSON.stringify(message)) != OK:
			_disconnect()

func _bounded(value: Variant, low: int, high: int) -> bool:
	return (value is int or value is float) and value >= low and value <= high and floor(value) == value

func _now() -> int:
	return int(Time.get_unix_time_from_system() * 1000.0)
