--!strict
-- Bit-packed wire encoding for destruction maps, state captures and poses.
type Capture = { MapId: number, Epoch: number, CaptureId: number, Seq: number }

type BakedData<M, P, G, L, R> = {
	Tier: number,
	PieceCount: number,
	LinkCount: number,
	Bounds: Bounds,
	Hash: number,
	Materials: { M },
	Pieces: { P },
	Groups: { G },
	Links: { L },
	Props: { MapProp },
	Ropes: { R },
}

export type Pose = { X: number, Y: number, Z: number, Index: number, A: number, B: number, C: number }

export type Bounds = { Min: Vector3, Max: Vector3 }

export type ClientMessage = {
	Kind: number,
	MapId: number,
	Epoch: number,
	CaptureId: number,
	Seq: number,
	Hash: number,
	Reason: number,
}

export type MapAnnouncement = { Kind: number, MapId: number, Epoch: number, Hash: number, PieceCount: number }

export type SharedMaterial = { Health: number, BreakAt: number, StageAt: { number } }

export type Material = SharedMaterial & {
	Density: number,
	Friction: number,
	Elasticity: number,
	MassExponent: number,
	Tension: number,
	Compression: number,
	Shear: number,
	Bend: number,
	BendRescale: number,
	Multiple: number,
	Offset: number,
	ScaleOffset: number,
	BreakDamage: number,
	BreakHealthFloor: number,
	LinkHealth: number,
	LinkDamageMultiplier: number,
	LinkImpactShare: number,
	ImpactEnabled: boolean,
	ImpactMultiplier: number,
	ImpactMin: number,
	ImpactCap: number,
	ImpactWorld: boolean,
	SlipTime: number,
	ReleaseImpulse: number,
	DestroyDelay: number,
	LooseChance: number,
	LooseStyle: number,
}

export type SharedPiece = { Building: number, Material: number, Health: number, Com: Vector3, Flags: number }

export type MapPiece = SharedPiece & {
	Region: number,
	Group: number,
	Mass: number,
	Inertia: { number },
	Safety: number,
	Weights: { number },
	SupportParent: number,
	HullCount: number,
}

export type SharedGroup = { Pieces: { number } }

export type MapGroup = SharedGroup & { Region: number, Safety: number }

export type SharedLink = { A: number, B: number, Point: Vector3 }

export type MapLink = SharedLink & { GroupLink: number, Edge: Vector3 }

export type GroupLink = { A: number, B: number, Baseline: number, Baked: number }

export type Region = {
	Building: number,
	State: number,
	SolveCost: number,
	MinSupports: number,
	SwingDamping: number,
	KeepOne: boolean,
}

export type MapProp = { Building: number, Health: number, Pieces: { number }, Flags: number }

export type SharedRope = { Hook: number, Piece: number, Region: number }

export type MapRope = SharedRope & { Anchor: Vector3, Length: number }

export type LooseStyle = {
	Kind: number,
	Frequency: number,
	DampingRatio: number,
	MaxStretch: number,
	Breakability: number,
	MinLifetime: number,
	LifetimePerMass: number,
}

export type SharedData = BakedData<SharedMaterial, SharedPiece, SharedGroup, SharedLink, SharedRope>

export type MapData =
	BakedData<Material, MapPiece, MapGroup, MapLink, MapRope>
	& { GroupLinks: { GroupLink }, Regions: { Region }, Styles: { LooseStyle } }

export type FullBody = {
	BodyId: number,
	Building: number,
	Asleep: boolean,
	Swinging: boolean,
	OriginPiece: number,
	CreatedSeq: number,
	Reference: Pose,
	Pose: Pose,
	Pieces: { number },
}

export type FullState = {
	PieceAlive: { boolean },
	PieceHealth: { number },
	PieceStage: { number },
	PieceOpen: { boolean },
	PieceGroup: { number },
	LinkAlive: { boolean },
	Bodies: { FullBody },
	PropAlive: { boolean },
	PropHealth: { number },
	RopeIntact: { boolean },
	Loose: { number },
	Piles: { { Building: number, Level: number } },
}

export type Full = FullState & Capture

export type FullChunk = Capture & { Index: number, Count: number, Total: number }

export type Delta = {
	MapId: number,
	Epoch: number,
	Seq: number,
	Time: number,
	Ops: { number },
	Lists: { { number } },
	Poses: { [number]: Pose }?,
	Swinging: { [number]: boolean }?,
}

export type PosePacket = {
	MapId: number,
	Epoch: number,
	RelSeq: number,
	PoseSeq: number,
	Time: number,
	Count: number,
	Building: { number },
	Body: { number },
	Small: { number },
	Poses: { Pose },
}

type Cursor = { Data: buffer, Bit: number, Limit: number, Failed: boolean, Grow: boolean? }
type MapContext = { MapId: number, Epoch: number, Hash: number, CaptureId: number, AckedSeq: number, SentSeq: number }

local POSITION_MAX = 524287
local ROOT_TWO = math.sqrt(2)
local m = {
	Version = 1,
	Kind = table.freeze({
		Hello = 0,
		Ready = 1,
		Ack = 2,
		NeedFull = 3,
		MapAdded = 4,
		MapRemoved = 5,
		Full = 6,
		Delta = 7,
		Pose = 8
	})
}

local function integer(value: number, minimum: number, maximum: number)
	if not (value >= minimum and value <= maximum and value % 1 == 0) then
		error("integer outside wire range", 2)
	end
end

local function finite(value: number)
	if not (value > -math.huge and value < math.huge) then
		error("non-finite wire value", 2)
	end
end

-- Returns a cursor over the buffer starting at the given bit offset.
local function cursor(b: buffer, bit: number?): Cursor
	local limit = buffer.len(b) * 8
	local offset = bit or 0
	integer(offset, 0, limit)
	return { Data = b, Bit = offset, Limit = limit, Failed = false }
end

local function growing(limitBytes: number, initialBytes: number?): Cursor
	integer(limitBytes, 1, 16777216)
	local initial = math.min(initialBytes or 128, limitBytes)
	integer(initial, 1, limitBytes)
	return { Data = buffer.create(initial), Bit = 0, Limit = limitBytes * 8, Failed = false, Grow = true }
end

local function failCursor(c: Cursor, reason: string): never
	c.Failed = true
	error(reason, 2)
end

local function checkWidth(c: Cursor, width: number)
	if c.Failed or not (width >= 0 and width <= 32 and width % 1 == 0 and c.Bit + width <= c.Limit) then
		failCursor(c, "bit stream exhausted or invalid width")
	end
end

-- Writes an unsigned value in the given bit width, growing the buffer when allowed.
local function put(w: Cursor, width: number, value: number): ()
	checkWidth(w, width)
	integer(value, 0, 2 ^ width - 1)
	local nextBit = w.Bit + width
	if w.Grow and nextBit > buffer.len(w.Data) * 8 then
		local bytes = math.min(w.Limit / 8, math.max(math.ceil(nextBit / 8), 2 * buffer.len(w.Data)))
		local expanded = buffer.create(bytes)
		buffer.copy(expanded, 0, w.Data)
		w.Data = expanded
	end
	if width > 0 then
		buffer.writebits(w.Data, w.Bit, width, value)
	end
	w.Bit = nextBit
end

-- Reads an unsigned value of the given bit width.
local function get(r: Cursor, width: number): number
	checkWidth(r, width)
	local value = if width == 0 then 0 else buffer.readbits(r.Data, r.Bit, width)
	r.Bit += width
	return value
end

-- Fails unless only zero padding remains before the end of the buffer.
local function finish(r: Cursor): ()
	local padding = (8 - r.Bit % 8) % 8
	if r.Bit + padding ~= r.Limit or get(r, padding) ~= 0 then
		failCursor(r, "trailing bytes or nonzero padding")
	end
end

local function rangeWidth(minimum: number, maximum: number): number
	integer(minimum, -4294967295, 4294967295)
	integer(maximum, minimum, math.min(4294967295, minimum + 4294967295))
	return 32 - bit32.countlz(maximum - minimum)
end

m.Reader = cursor
m.Writer = cursor
m.ReadBits = get
m.WriteBits = put
m.Finish = finish

-- Writes an integer in an inclusive range using the fewest bits for that range.
function m.WriteRange(w: Cursor, minimum: number, maximum: number, value: number): ()
	local width = rangeWidth(minimum, maximum)
	integer(value, minimum, maximum)
	put(w, width, value - minimum)
end

-- Reads an integer written by WriteRange with the same range.
function m.ReadRange(r: Cursor, minimum: number, maximum: number): number
	local value = minimum + get(r, rangeWidth(minimum, maximum))
	if value > maximum then
		failCursor(r, "unused range code")
	end
	return value
end

-- Returns whether a 16-bit sequence is newer than the previous one, with wraparound.
function m.IsNewer(seq: number, previous: number): boolean
	integer(seq, 0, 65535)
	integer(previous, 0, 65535)
	local distance = (seq - previous) % 65536
	return distance > 0 and distance < 32768
end

-- Quantizes health against its start value to 0-255, keeping any nonzero health above 0.
function m.QuantizeHealth(health: number, start: number): number
	finite(start)
	if not (start > 0 and health >= 0 and health <= start) then
		error("invalid health", 2)
	end
	return if health == 0 then 0 else math.max(1, math.ceil((health / start) * 255))
end

-- Quantizes seconds to a wrapping 24-bit millisecond count.
function m.QuantizeTime(seconds: number): number
	finite(seconds)
	return math.floor((seconds % 16777.216) * 1000 + 0.5) % 16777216
end

local function axisBounds(lo: number, hi: number)
	finite(lo)
	finite(hi)
	if lo >= hi then
		error("invalid pose bounds", 2)
	end
end

local function quantizeAxis(value: number, lo: number, hi: number): number
	axisBounds(lo, hi)
	finite(value)
	return math.round((math.clamp(value, lo, hi) - lo) / (hi - lo) * POSITION_MAX)
end

local function dequantizeAxis(q: number, lo: number, hi: number): number
	axisBounds(lo, hi)
	integer(q, 0, 4294967295)
	return lo + (hi - lo) * (math.min(q, POSITION_MAX) / POSITION_MAX)
end

local function component(value: number): number
	return math.round(math.clamp((value * ROOT_TWO + 1) * 0.5, 0, 1) * 1023)
end

-- Quantizes the position within the bounds and the rotation into out.
function m.QuantizePose(bounds: Bounds, position: Vector3, rotation: CFrame, out: Pose): ()
	local x = quantizeAxis(position.X, bounds.Min.X, bounds.Max.X)
	local y = quantizeAxis(position.Y, bounds.Min.Y, bounds.Max.Y)
	local z = quantizeAxis(position.Z, bounds.Min.Z, bounds.Max.Z)
	local _, _, _, xx, xy, xz, yx, yy, yz, zx, zy, zz = rotation:GetComponents()
	finite(xx + xy + xz + yx + yy + yz + zx + zy + zz)
	-- Four times each quaternion component squared. Divide by the largest
	-- component so half turns and rotations close to identity stay well conditioned.
	local qx = 1 + xx - yy - zz
	local qy = 1 - xx + yy - zz
	local qz = 1 - xx - yy + zz
	local qw = 1 + xx + yy + zz
	local largest = math.max(qx, qy, qz, qw)
	local scale = 0.5 / math.sqrt(largest)
	local index, a, b, c
	if largest == qw then
		index, a, b, c = 3, zy - yz, xz - zx, yx - xy
	elseif largest == qz then
		index, a, b, c = 2, xz + zx, yz + zy, yx - xy
	elseif largest == qy then
		index, a, b, c = 1, xy + yx, yz + zy, xz - zx
	else
		index, a, b, c = 0, xy + yx, xz + zx, zy - yz
	end
	out.X, out.Y, out.Z, out.Index = x, y, z, index
	out.A, out.B, out.C = component(a * scale), component(b * scale), component(c * scale)
end

local function rotationTail(a: number, b: number, c: number): (number, number, number, number)
	integer(a, 0, 1023)
	integer(b, 0, 1023)
	integer(c, 0, 1023)
	local x = (2 * a / 1023 - 1) / ROOT_TWO
	local y = (2 * b / 1023 - 1) / ROOT_TWO
	local z = (2 * c / 1023 - 1) / ROOT_TWO
	local missing = 1 - x * x - y * y - z * z
	if missing < 0 then
		error("impossible smallest-three rotation", 2)
	end
	return x, y, z, math.sqrt(missing)
end

local function checkPose(p: Pose)
	integer(p.X, 0, POSITION_MAX)
	integer(p.Y, 0, POSITION_MAX)
	integer(p.Z, 0, POSITION_MAX)
	integer(p.Index, 0, 3)
	rotationTail(p.A, p.B, p.C)
end

-- Returns the world coordinates of a quantized pose's position.
function m.DequantizePosition(bounds: Bounds, p: Pose): (number, number, number)
	return dequantizeAxis(p.X, bounds.Min.X, bounds.Max.X),
		dequantizeAxis(p.Y, bounds.Min.Y, bounds.Max.Y),
		dequantizeAxis(p.Z, bounds.Min.Z, bounds.Max.Z)
end

-- Returns the world position and rotation of a quantized pose.
function m.DequantizePose(bounds: Bounds, p: Pose): (Vector3, CFrame)
	integer(p.Index, 0, 3)
	local pos = Vector3.new(m.DequantizePosition(bounds, p))
	local a, b, c, d = rotationTail(p.A, p.B, p.C)
	if p.Index == 0 then
		return pos, CFrame.new(0, 0, 0, d, a, b, c)
	elseif p.Index == 1 then
		return pos, CFrame.new(0, 0, 0, a, d, b, c)
	elseif p.Index == 2 then
		return pos, CFrame.new(0, 0, 0, a, b, d, c)
	end
	return pos, CFrame.new(0, 0, 0, a, b, c, d)
end

local function putAxis(w: Cursor, value: number, reference: number?)
	local offset = if reference then value - reference else math.huge
	if offset >= -16 and offset <= 15 then
		put(w, 1, 1)
		put(w, 5, offset + 16)
	else
		put(w, 1, 0)
		put(w, 19, value)
	end
end

local function putPose(w: Cursor, p: Pose, ref: Pose?)
	checkPose(p)
	if ref then
		checkPose(ref)
	end
	putAxis(w, p.X, if ref then ref.X else nil)
	putAxis(w, p.Y, if ref then ref.Y else nil)
	putAxis(w, p.Z, if ref then ref.Z else nil)
	if ref and ref.Index == p.Index then
		local a, b, c = p.A - ref.A, p.B - ref.B, p.C - ref.C
		if math.min(a, b, c) >= -4 and math.max(a, b, c) <= 3 then
			put(w, 1, 1)
			put(w, 3, a + 4)
			put(w, 3, b + 4)
			put(w, 3, c + 4)
			return
		end
	end
	put(w, 1, 0)
	put(w, 2, p.Index)
	put(w, 10, p.A)
	put(w, 10, p.B)
	put(w, 10, p.C)
end

local function getAxis(r: Cursor): (number, number)
	if get(r, 1) == 1 then
		return get(r, 5) - 16, 1
	end
	return get(r, 19), 0
end

local function getPoseFields(r: Cursor): (Pose, number)
	local x, sx = getAxis(r)
	local y, sy = getAxis(r)
	local z, sz = getAxis(r)
	local small = sx + 2 * sy + 4 * sz
	local index, a, b, c
	if get(r, 1) == 1 then
		small += 8
		index, a, b, c = 0, get(r, 3) - 4, get(r, 3) - 4, get(r, 3) - 4
	else
		index, a, b, c = get(r, 2), get(r, 10), get(r, 10), get(r, 10)
		rotationTail(a, b, c)
	end
	return { X = x, Y = y, Z = z, Index = index, A = a, B = b, C = c }, small
end

local function resolvePose(p: Pose, small: number, ref: Pose?): Pose
	integer(small, 0, 15)
	if small == 0 then
		checkPose(p)
		return p
	end
	if not ref then
		error("relative pose without a body reference", 2)
	end
	checkPose(ref)
	local rotation = small >= 8
	local absolute = {
		X = if bit32.btest(small, 1) then ref.X + p.X else p.X,
		Y = if bit32.btest(small, 2) then ref.Y + p.Y else p.Y,
		Z = if bit32.btest(small, 4) then ref.Z + p.Z else p.Z,
		Index = if rotation then ref.Index else p.Index,
		A = if rotation then ref.A + p.A else p.A,
		B = if rotation then ref.B + p.B else p.B,
		C = if rotation then ref.C + p.C else p.C
	}
	checkPose(absolute)
	return absolute
end

local function getPose(r: Cursor, ref: Pose?): Pose
	local p, small = getPoseFields(r)
	return resolvePose(p, small, ref)
end

-- Resolve offsets only after the caller selects the live body's reliable reference.
function m.ResolvePose(p: Pose, small: number, ref: Pose?): (boolean, Pose | string)
	return pcall(resolvePose, p, small, ref)
end

local lengths = { [0] = 2, 9, 8, 6, 11, 5 }

local function messageWriter(kind: number, mapId: number, epoch: number): Cursor
	local w = cursor(buffer.create(lengths[kind]))
	put(w, 8, kind)
	put(w, 8, m.Version)
	if kind ~= m.Kind.Hello then
		put(w, 8, mapId)
		put(w, 16, epoch)
	end
	return w
end

-- Encodes a client message.
function m.EncodeClient(message: ClientMessage): buffer
	local kind = message.Kind
	integer(kind, m.Kind.Hello, m.Kind.NeedFull)
	local w = messageWriter(kind, message.MapId, message.Epoch)
	if kind == m.Kind.Ready then
		put(w, 32, message.Hash)
	elseif kind == m.Kind.Ack then
		put(w, 8, message.CaptureId)
		put(w, 16, message.Seq)
	elseif kind == m.Kind.NeedFull then
		put(w, 8, message.Reason)
	end
	return w.Data
end

local function messageHeader(b: buffer, first: number, last: number): (Cursor, number)
	local r = cursor(b)
	local kind = get(r, 8)
	if kind < first or kind > last or get(r, 8) ~= m.Version or buffer.len(b) ~= lengths[kind] then
		error("invalid message kind, version or length", 2)
	end
	return r, kind
end

local function readClient(b: buffer, context: MapContext?): ClientMessage
	local r, kind = messageHeader(b, m.Kind.Hello, m.Kind.NeedFull)
	local result = { Kind = kind, MapId = 0, Epoch = 0, CaptureId = 0, Seq = 0, Hash = 0, Reason = 0 }
	if kind == m.Kind.Hello then
		return result
	end
	result.MapId, result.Epoch = get(r, 8), get(r, 16)
	if context and (result.MapId ~= context.MapId or result.Epoch ~= context.Epoch) then
		error("unknown map or stale epoch", 2)
	end
	if kind == m.Kind.Ready then
		result.Hash = get(r, 32)
		if context and result.Hash ~= context.Hash then
			error("map hash mismatch", 2)
		end
	elseif kind == m.Kind.Ack then
		result.CaptureId, result.Seq = get(r, 8), get(r, 16)
		if context then
			local span = (context.SentSeq - context.AckedSeq) % 65536
			local advance = (result.Seq - context.AckedSeq) % 65536
			if result.CaptureId ~= context.CaptureId or span >= 32768 or advance == 0 or advance > span then
				error("ack outside capture or sent window", 2)
			end
		end
	else
		result.Reason = get(r, 8)
	end
	return result
end

-- Decodes a client message, checked against the map context when given; returns ok and the result.
function m.DecodeClient(b: buffer, context: MapContext?): (boolean, ClientMessage | string)
	return pcall(readClient, b, context)
end

-- Encodes a map-added announcement.
function m.EncodeMapAdded(mapId: number, epoch: number, hash: number, pieceCount: number): buffer
	integer(pieceCount, 0, 6000)
	local w = messageWriter(m.Kind.MapAdded, mapId, epoch)
	put(w, 32, hash)
	put(w, 16, pieceCount)
	return w.Data
end

-- Encodes a map-removed announcement.
function m.EncodeMapRemoved(mapId: number, epoch: number): buffer
	return messageWriter(m.Kind.MapRemoved, mapId, epoch).Data
end

local function readAnnouncement(b: buffer): MapAnnouncement
	local r, kind = messageHeader(b, m.Kind.MapAdded, m.Kind.MapRemoved)
	local mapId, epoch = get(r, 8), get(r, 16)
	local hash, pieceCount = 0, 0
	if kind == m.Kind.MapAdded then
		hash = get(r, 32)
		pieceCount = get(r, 16)
		integer(pieceCount, 0, 6000)
	end
	return { Kind = kind, MapId = mapId, Epoch = epoch, Hash = hash, PieceCount = pieceCount }
end

-- Decodes a map-added or map-removed announcement; returns ok and the result.
function m.DecodeAnnouncement(b: buffer): (boolean, MapAnnouncement | string)
	return pcall(readAnnouncement, b)
end

-- Blob headers start with kind and version. Shared then carries identity, server CRC,
-- tier, bounds and nine table counts. Identity covers all bytes following its field.
-- Rows follow schema order; variable lists follow all fixed rows on their own side.
const SHARED_BLOB, SERVER_BLOB, BLOB_CAP = 0xD0, 0xD1, 16 * 1024 * 1024
const BLOB_TIERS = { [100] = true, [500] = true, [1500] = true, [3000] = true, [6000] = true }
const CRC_TABLE = table.create(256, 0)
for i = 0, 255 do
	local crc = i
	for _ = 1, 8 do
		crc = bit32.bxor(bit32.rshift(crc, 1), if bit32.btest(crc, 1) then 0xEDB88320 else 0)
	end
	CRC_TABLE[i + 1] = crc
end

local function blobCRC(b: buffer, offset: number, slice: (() -> ())?): number
	local crc = 0xFFFFFFFF
	for start = offset, buffer.len(b) - 1, 4096 do
		if slice then slice() end
		for i = start, math.min(start + 4095, buffer.len(b) - 1) do
			const slot = bit32.band(bit32.bxor(crc, buffer.readu8(b, i)), 255) + 1
			crc = bit32.bxor(bit32.rshift(crc, 8), CRC_TABLE[slot])
		end
	end
	return bit32.bnot(crc)
end

-- Returns the CRC-32 of the buffer, excluding a shared blob's stored identity.
function m.Hash(b: buffer): number
	-- The stored identity is excluded from its own checksum.
	if buffer.len(b) >= 72 and buffer.readu8(b, 0) == SHARED_BLOB and buffer.readu8(b, 1) == m.Version then
		return blobCRC(b, 6)
	end
	return blobCRC(b, 0)
end

-- Live reference maxima use the corresponding count in the shared header.
type BlobStream = { Data: buffer, Pos: number, Reading: boolean, Slice: (() -> ())? }
type BlobSchema = { Name: string, Fields: { { Name: string, Kind: string } }, Width: number, Lists: { string } }
type BlobCounts = { [string]: number }
-- The field schema supplies and checks the concrete type at each dynamic key.
type BlobRow = { [string]: any }
const BLOB_IDS: { [string]: string } = {
	material = "Materials",
	piece = "Pieces",
	group = "Groups",
	region = "Regions",
	groupLink = "GroupLinks",
	hook = "Props",
	parent = "Pieces"
}
const BLOB_LIMITS: BlobCounts = {
	Materials = 63,
	Pieces = 6000,
	Groups = 6000,
	Links = 16000,
	GroupLinks = 16000,
	Regions = 1023,
	Props = 4095,
	Ropes = 255,
	Styles = 65536
}
const BLOB_WIDTHS: BlobCounts = {
	byte = 1,
	bool = 1,
	kind = 1,
	state = 1,
	material = 1,
	pieceFlags = 1,
	propFlags = 1,
	style = 2,
	id = 1,
	building = 2,
	piece = 2,
	group = 2,
	parent = 2,
	groupLink = 2,
	region = 2,
	hook = 2,
	word = 2,
	real = 4,
	vec = 12,
	edge = 3,
	tensor = 24
}
local function blobSchema(name: string, fixed: string, lists: { string }?): BlobSchema
	const fields = {}
	local width = 0
	for field, kind in string.gmatch(fixed, "(%w+):(%w+)") do
		assert(kind)
		table.insert(fields, { Name = field, Kind = kind })
		width += assert(BLOB_WIDTHS[kind])
	end
	return { Name = name, Fields = fields, Width = width, Lists = lists or {} }
end

const SHARED_TABLES = {
	blobSchema("Materials", "Id:id Health:real BreakAt:real", { "StageAt" }),
	blobSchema("Pieces", "Building:building Material:material Health:real Com:vec Flags:pieceFlags"),
	blobSchema("Groups", "", { "Pieces" }),
	blobSchema("Links", "A:piece B:piece Point:vec"),
	blobSchema("Props", "Building:building Health:real Flags:propFlags", { "Pieces" }),
	blobSchema("Ropes", "Hook:hook Piece:piece Region:region")
}
const SERVER_TABLES = {
	blobSchema(
		"Materials",
		"Density:real Friction:real Elasticity:real MassExponent:real Tension:real Compression:real Shear:real Bend:real BendRescale:real Multiple:real Offset:real ScaleOffset:real BreakDamage:real BreakHealthFloor:real LinkHealth:real LinkDamageMultiplier:real LinkImpactShare:real ImpactEnabled:bool ImpactMultiplier:real ImpactMin:real ImpactCap:real ImpactWorld:bool SlipTime:real ReleaseImpulse:real DestroyDelay:real LooseChance:real LooseStyle:style"
	),
	blobSchema(
		"Pieces",
		"Region:region Group:group Mass:real Inertia:tensor Safety:real SupportParent:parent HullCount:word",
		{ "Weights" }
	),
	blobSchema("Groups", "Region:region Safety:real"),
	blobSchema("Links", "GroupLink:groupLink Edge:edge"),
	blobSchema("GroupLinks", "A:group B:group Baseline:real Baked:word"),
	blobSchema(
		"Regions",
		"Building:building State:state SolveCost:real MinSupports:byte SwingDamping:real KeepOne:bool"
	),
	blobSchema("Ropes", "Anchor:vec Length:real"),
	blobSchema(
		"Styles",
		"Kind:kind Frequency:real DampingRatio:real MaxStretch:real Breakability:real MinLifetime:real LifetimePerMass:real"
	)
}
const BLOB_TABLE_NAMES =
	{ "Materials", "Pieces", "Groups", "Links", "GroupLinks", "Regions", "Props", "Ropes", "Styles" }

local function blobInteger(n: unknown, low: number, high: number): number
	if type(n) ~= "number" or n % 1 ~= 0 or n < low or n > high then
		error("invalid map integer (expected " .. low .. ".." .. high .. ")", 2)
	end
	return n
end

local function blobArray(t: any, cap: number): number
	if type(t) ~= "table" then
		error("missing map array", 2)
	end
	const n = blobInteger(#t, 0, cap)
	local entries = 0
	for k in t do
		blobInteger(k, 1, n)
		entries += 1
	end
	if entries ~= n then
		error("sparse map array", 2)
	end
	return n
end

local function blobReader(b: buffer): BlobStream
	if typeof(b) ~= "buffer" or buffer.len(b) > BLOB_CAP then
		error("invalid map blob size", 2)
	end
	return { Data = b, Pos = 0, Reading = true }
end

local function blobWriter(): BlobStream
	return { Data = buffer.create(256), Pos = 0, Reading = false }
end

local function blobRoom(s: BlobStream, bytes: number)
	const limit = s.Pos + bytes
	if limit > BLOB_CAP then
		error("map blob exceeds 16 MiB", 2)
	end
	const capacity = buffer.len(s.Data)
	if limit > capacity then
		if s.Reading then
			error("truncated map blob", 2)
		end
		const grown = buffer.create(math.min(BLOB_CAP, math.max(capacity * 2, limit)))
		buffer.copy(grown, 0, s.Data, 0, s.Pos)
		s.Data = grown
	end
end

local function blobFinish(s: BlobStream): buffer
	if s.Reading then
		if s.Pos ~= buffer.len(s.Data) then
			error("trailing map bytes", 2)
		end
		return s.Data
	end
	const result = buffer.create(s.Pos)
	buffer.copy(result, 0, s.Data, 0, s.Pos)
	return result
end

local function blobUInt(s: BlobStream, value: unknown, width: number, low: number, high: number): number
	blobRoom(s, width)
	const offset = s.Pos
	s.Pos += width
	if s.Reading then
		if width == 1 then
			value = buffer.readu8(s.Data, offset)
		elseif width == 2 then
			value = buffer.readu16(s.Data, offset)
		else
			value = buffer.readu32(s.Data, offset)
		end
	end
	const integer = blobInteger(value, low, high)
	if not s.Reading then
		if width == 1 then
			buffer.writeu8(s.Data, offset, integer)
		elseif width == 2 then
			buffer.writeu16(s.Data, offset, integer)
		else
			buffer.writeu32(s.Data, offset, integer)
		end
	end
	return integer
end

local function blobReal(s: BlobStream, value: unknown): number
	blobRoom(s, 4)
	const offset = s.Pos
	s.Pos += 4
	if s.Reading then
		value = buffer.readf32(s.Data, offset)
	end
	if type(value) ~= "number" or not (math.abs(value) <= 3.4028234663852886e38) then
		error("non-finite map f32", 2)
	end
	if not s.Reading then
		buffer.writef32(s.Data, offset, value)
	end
	return value
end

local function blobVec(s: BlobStream, value: any, edge: boolean): Vector3
	if not s.Reading and typeof(value) ~= "Vector3" then
		error("invalid map vector", 2)
	end
	if not edge then
		const x = blobReal(s, if s.Reading then nil else value.X)
		const y = blobReal(s, if s.Reading then nil else value.Y)
		const z = blobReal(s, if s.Reading then nil else value.Z)
		return if s.Reading then Vector3.new(x, y, z) else value
	end
	blobRoom(s, 3)
	const p = s.Pos
	s.Pos += 3
	if s.Reading then
		return Vector3.new(
			buffer.readi8(s.Data, p) / 8,
			buffer.readi8(s.Data, p + 1) / 8,
			buffer.readi8(s.Data, p + 2) / 8
		)
	end
	const edgeValue = value :: Vector3
	for i, axis in { edgeValue.X, edgeValue.Y, edgeValue.Z } do
		if not (axis >= -16 and axis <= 15.875) then
			error("map half-edge exceeds i8 range", 2)
		end
		buffer.writei8(s.Data, p + i - 1, math.round(axis * 8))
	end
	return value
end

local function blobField(s: BlobStream, kind: string, value: any, counts: BlobCounts, id: number): any
	if kind == "id" then
		return blobUInt(s, id, 1, id, id)
	elseif kind == "real" then
		return blobReal(s, value)
	elseif kind == "vec" or kind == "edge" then
		return blobVec(s, value, kind == "edge")
	elseif kind == "tensor" then
		if not s.Reading and blobArray(value, 6) ~= 6 then
			error("map inertia needs six components", 2)
		end
		const a = if s.Reading then table.create(6) else value
		for i = 1, 6 do
			const part = blobReal(s, a[i])
			if s.Reading then
				a[i] = part
			end
		end
		return a
	elseif kind == "bool" then
		if not s.Reading and type(value) ~= "boolean" then
			error("invalid map flag", 2)
		end
		return blobUInt(s, if value then 1 else 0, 1, 0, 1) == 1
	end
	const target = BLOB_IDS[kind]
	if target then
		return blobUInt(
			s,
			value,
			BLOB_WIDTHS[kind],
			if kind == "parent" or kind == "groupLink" then 0 else 1,
			counts[target]
		)
	elseif kind == "building" then
		return blobUInt(s, value, 2, 1, 1023)
	elseif kind == "style" then
		return blobUInt(s, value, 2, 0, counts.Styles - 1)
	elseif kind == "kind" then
		return blobUInt(s, value, 1, 0, 1)
	elseif kind == "state" then
		return blobUInt(s, value, 1, 0, 2)
	elseif kind == "pieceFlags" then
		return blobUInt(s, value, 1, 0, 127)
	elseif kind == "propFlags" then
		return blobUInt(s, value, 1, 0, 7)
	elseif kind == "byte" then
		return blobUInt(s, value, 1, 0, 255)
	else
		return blobUInt(s, value, 2, 0, 65535)
	end
end

local function blobList(s: BlobStream, row: BlobRow, field: string, counts: BlobCounts, limit: number)
	const members = field == "Pieces"
	const n = blobUInt(s, if s.Reading then nil else blobArray(row[field], limit), 2, 0, limit)
	if field == "Weights" and n ~= 0 and n ~= 4 then
		error("expected zero or four strain weights", 2)
	end
	blobRoom(s, n * (if members then 2 else 4))
	const list = if s.Reading then table.create(n) else row[field]
	for i = 1, n do
		if s.Slice and i % 128 == 0 then s.Slice() end
		const value = if members then blobUInt(s, list[i], 2, 1, counts.Pieces) else blobReal(s, list[i])
		if s.Reading then
			list[i] = value
		end
	end
	if s.Reading then
		row[field] = list
	end
	return n
end

local function blobTables(s: BlobStream, data: BlobRow, counts: BlobCounts, schemas: { BlobSchema })
	for _, schema in schemas do
		const n = counts[schema.Name]
		blobUInt(s, n, 4, n, n)
		blobRoom(s, n * schema.Width)
		if s.Reading and not data[schema.Name] then
			data[schema.Name] = table.create(n)
		end
		const rows: { BlobRow } = data[schema.Name]
		for i = 1, n do
			if s.Slice and i % 32 == 1 then s.Slice() end
			local row = rows[i]
			if s.Reading and not row then
				row = {}
				rows[i] = row
			end
			for _, field in schema.Fields do
				const value = blobField(s, field.Kind, row[field.Name], counts, i)
				if s.Reading and field.Kind ~= "id" then
					row[field.Name] = value
				end
			end
		end
	end
	for _, schema in schemas do
		if #schema.Lists == 0 then
			continue
		end
		local remainingMembers = counts.Pieces
		for index, row in data[schema.Name] do
			if s.Slice and index % 32 == 1 then s.Slice() end
			for _, field in schema.Lists do
				const limit = if field == "Pieces" then remainingMembers elseif field == "StageAt" then 3 else 4
				const length = blobList(s, row, field, counts, limit)
				if schema.Name == "Groups" then
					remainingMembers -= length
				end
			end
		end
	end
end

local function blobHeader(s: BlobStream, data: BlobRow): BlobCounts
	const counts: BlobCounts = {}
	const tier = blobUInt(s, data.Tier, 2, 1, 6000)
	if not BLOB_TIERS[tier] then
		error("unknown map tier", 2)
	end
	const lo = blobVec(s, if s.Reading then nil else data.Bounds.Min, false)
	const hi = blobVec(s, if s.Reading then nil else data.Bounds.Max, false)
	if lo.X >= hi.X or lo.Y >= hi.Y or lo.Z >= hi.Z then
		error("invalid map quantisation bounds", 2)
	end
	for _, name in BLOB_TABLE_NAMES do
		local cap = BLOB_LIMITS[name]
		if name == "Pieces" then
			cap = tier
		elseif name == "Groups" then
			cap = counts.Pieces
		elseif name == "GroupLinks" then
			cap = counts.Links
		end
		counts[name] = blobUInt(s, if s.Reading then nil else blobArray(data[name], cap), 4, 0, cap)
	end
	if counts.Styles < 1 then
		error("map has no default loose style", 2)
	end
	if s.Reading then
		data.Tier, data.PieceCount, data.LinkCount = tier, counts.Pieces, counts.Links
		data.Bounds = { Min = lo, Max = hi }
	elseif data.PieceCount ~= counts.Pieces or data.LinkCount ~= counts.Links then
		error("map header count mismatch", 2)
	end
	return counts
end

local function blobLinks(data: BlobRow, server: boolean, slice: (() -> ())?)
	const membership: { number } = table.create(data.PieceCount, 0)
	for group, row in data.Groups do
		if #row.Pieces == 0 then
			error("empty baked group", 2)
		end
		if slice and group % 128 == 1 then slice() end
		for index, piece in row.Pieces do
			if slice and index % 512 == 0 then slice() end
			if membership[piece] ~= 0 then
				error("duplicate group membership", 2)
			end
			membership[piece] = group
		end
	end
	for id, piece in data.Pieces do
		if slice and id % 512 == 0 then slice() end
		if
			membership[id] == 0
			or (server and (membership[id] ~= piece.Group or data.Groups[piece.Group].Region ~= piece.Region))
		then
			error("inconsistent map piece group", 2)
		end
	end
	const baked: { number } = {}
	for id, link in data.Links do
		if slice and id % 512 == 0 then slice() end
		if link.A >= link.B then
			error("unordered map link", 2)
		end
		if server then
			const a, b = membership[link.A], membership[link.B]
			if a == b then
				if link.GroupLink ~= 0 then
					error("internal link has a group link", 2)
				end
			else
				const g = data.GroupLinks[link.GroupLink]
				if not g or g.A ~= math.min(a, b) or g.B ~= math.max(a, b) then
					error("mismatched group link", 2)
				end
				baked[link.GroupLink] = (baked[link.GroupLink] or 0) + 1
			end
		end
	end
	if server then
		for id, link in data.GroupLinks do
			if link.A >= link.B or baked[id] ~= link.Baked then
				error("invalid baked group link", 2)
			end
		end
	end
end

local function blobKind(s: BlobStream, kind: number)
	blobUInt(s, kind, 1, kind, kind)
	blobUInt(s, m.Version, 1, m.Version, m.Version)
end

-- Encodes map data into its shared and server blobs.
function m.EncodeMap(data: MapData): (buffer, buffer)
	const shared, server = blobWriter(), blobWriter()
	blobKind(shared, SHARED_BLOB)
	blobUInt(shared, 0, 4, 0, 0xFFFFFFFF)
	blobUInt(shared, 0, 4, 0, 0xFFFFFFFF)
	const rows = (data :: any) :: BlobRow
	const counts = blobHeader(shared, rows)
	blobTables(shared, rows, counts, SHARED_TABLES)
	blobKind(server, SERVER_BLOB)
	blobTables(server, rows, counts, SERVER_TABLES)
	blobLinks(rows, true)
	const sharedBytes, serverBytes = blobFinish(shared), blobFinish(server)
	buffer.writeu32(sharedBytes, 6, blobCRC(serverBytes, 0))
	buffer.writeu32(sharedBytes, 2, blobCRC(sharedBytes, 6))
	return sharedBytes, serverBytes
end

local function blobDecode(shared: buffer, server: buffer?, slice: (() -> ())?): any
	const sharedReader = blobReader(shared)
	sharedReader.Slice = slice
	blobKind(sharedReader, SHARED_BLOB)
	const identity = blobUInt(sharedReader, nil, 4, 0, 0xFFFFFFFF)
	const serverCRC = blobUInt(sharedReader, nil, 4, 0, 0xFFFFFFFF)
	if identity ~= blobCRC(shared, 6, slice) then
		error("shared map checksum mismatch", 2)
	end
	const data: BlobRow = { Hash = identity }
	const counts = blobHeader(sharedReader, data)
	blobTables(sharedReader, data, counts, SHARED_TABLES)
	blobFinish(sharedReader)
	if server ~= nil then
		const serverReader = blobReader(server)
		blobKind(serverReader, SERVER_BLOB)
		if serverCRC ~= blobCRC(server, 0) then
			error("server map checksum mismatch", 2)
		end
		blobTables(serverReader, data, counts, SERVER_TABLES)
		blobFinish(serverReader)
	end
	blobLinks(data, server ~= nil, slice)
	return data
end

-- Decodes the shared map blob; returns ok and the result.
function m.DecodeShared(shared: buffer, slice: (() -> ())?): (boolean, SharedData | string)
	return pcall(blobDecode, shared, nil, slice)
end

-- Decodes the shared and server blobs into map data; returns ok and the result.
function m.DecodeMap(shared: buffer, server: buffer): (boolean, MapData | string)
	if typeof(server) ~= "buffer" then
		return false, "missing server map blob"
	end
	return pcall(blobDecode, shared, server)
end

-- Ops contains (op, a, b, c) rows. GroupSplit, BodyCreated and BodySplit put their
-- piece-list index in c. LooseCreated/Broken put their link-list index in a.
-- BodyCreated.Swinging and BodySplit/BodyRef.Poses are keyed by one-based row number.
local CHUNK_HEADER = 14
local DELTA_HEADER = 10
local POSE_HEADER = 13
m.MaxFullChunkBytes = 16384
m.MaxDeltaBytes = 4096
m.MaxPoseBytes = 900

local function captureBound(pieces: number, links: number): number
	-- Fixed fields plus the longest legal lists. A piece can belong to only one body.
	return math.ceil((81 + 38 * pieces + 15 * links + 250 * math.min(1023, pieces) + 9 * 4095 + 255 + 18 * 1023) / 8)
end

local function checked(value: number, low: number, high: number): number
	integer(value, low, high)
	return value
end

local function readBounded(r: Cursor, width: number, low: number, high: number): number
	return checked(get(r, width), low, high)
end

local function available(r: Cursor, count: number, width: number)
	if count * width > r.Limit - r.Bit then
		failCursor(r, "truncated record array")
	end
end

local function unique(seen: { [number]: boolean }, id: number)
	if seen[id] then
		error("duplicate record id", 2)
	end
	seen[id] = true
end

local function booleanBit(value: boolean): number
	if type(value) ~= "boolean" then
		error("expected boolean", 2)
	end
	return if value then 1 else 0
end

local function writeFlags(w: Cursor, values: { boolean }, width: number, maximum: number)
	put(w, width, checked(#values, 0, maximum))
	for i = 1, #values do
		put(w, 1, booleanBit(values[i]))
	end
end

local function readFlags(r: Cursor, width: number, maximum: number, expected: number?): { boolean }
	local count = readBounded(r, width, 0, maximum)
	if expected ~= nil and count ~= expected then
		error("capture count differs from map", 2)
	end
	available(r, count, 1)
	local values = table.create(count) :: { boolean }
	for i = 1, count do
		values[i] = get(r, 1) ~= 0
	end
	return values
end

local function writeIds(
	w: Cursor,
	values: { number },
	countWidth: number,
	width: number,
	maxId: number,
	seen: { [number]: boolean }?
)
	put(w, countWidth, checked(#values, 1, maxId))
	local used = seen or {}
	for i = 1, #values do
		local id = checked(values[i], 1, maxId)
		unique(used, id)
		put(w, width, id)
	end
end

local function readIds(
	r: Cursor,
	countWidth: number,
	width: number,
	maxId: number,
	left: number?,
	seen: { [number]: boolean }?
): { number }
	local count = readBounded(r, countWidth, 1, left or maxId)
	available(r, count, width)
	local values = table.create(count) :: { number }
	local used = seen or {}
	for i = 1, count do
		local id = readBounded(r, width, 1, maxId)
		unique(used, id)
		values[i] = id
	end
	return values
end

local function stateHeader(w: Cursor, kind: number, mapId: number, epoch: number)
	put(w, 8, kind)
	put(w, 8, m.Version)
	put(w, 8, mapId)
	put(w, 16, epoch)
end

local function stateReader(b: buffer, kind: number, minBytes: number, maxBytes: number): Cursor
	if typeof(b) ~= "buffer" then
		error("expected buffer", 2)
	end
	integer(buffer.len(b), minBytes, maxBytes)
	local r = cursor(b)
	if get(r, 8) ~= kind or get(r, 8) ~= m.Version then
		error("invalid packet header", 2)
	end
	return r
end

local function bufferPrefix(b: buffer, bytes: number): buffer
	if buffer.len(b) == bytes then
		return b
	end
	local out = buffer.create(bytes)
	buffer.copy(out, 0, b, 0, bytes)
	return out
end

local function membership(alive: { boolean }, groups: { number }, owned: { [number]: boolean })
	for i = 1, #alive do
		if (owned[i] == true) ~= (alive[i] and groups[i] == 0) then
			error("piece/body membership mismatch", 2)
		end
	end
end

-- Encodes a full capture as chunk datagrams of at most chunkBytes each.
function m.EncodeFull(full: Full, chunkBytes: number): { buffer }
	integer(chunkBytes, CHUNK_HEADER + 1, m.MaxFullChunkBytes)
	local pieces = checked(#full.PieceAlive, 0, 6000)
	local links = checked(#full.LinkAlive, 0, 16000)
	local w = growing(captureBound(pieces, links))
	writeFlags(w, full.PieceAlive, 13, 6000)
	for i = 1, pieces do
		if full.PieceAlive[i] then
			put(w, 8, checked(full.PieceHealth[i], 1, 255))
			put(w, 2, full.PieceStage[i])
			put(w, 1, booleanBit(full.PieceOpen[i]))
			put(w, 13, checked(full.PieceGroup[i], 0, pieces))
		end
	end
	writeFlags(w, full.LinkAlive, 14, 16000)
	put(w, 10, checked(#full.Bodies, 0, math.min(1023, pieces)))
	local bodyIds, owned = {}, {}
	for i = 1, #full.Bodies do
		local body = full.Bodies[i]
		unique(bodyIds, checked(body.BodyId, 1, 1023))
		put(w, 10, body.BodyId)
		put(w, 10, checked(body.Building, 1, 1023))
		put(w, 1, booleanBit(body.Asleep))
		put(w, 1, booleanBit(body.Swinging))
		put(w, 13, checked(body.OriginPiece, 1, pieces))
		put(w, 16, body.CreatedSeq)
		putPose(w, body.Reference, nil)
		putPose(w, body.Pose, body.Reference)
		writeIds(w, body.Pieces, 13, 13, pieces, owned)
	end
	membership(full.PieceAlive, full.PieceGroup, owned)
	writeFlags(w, full.PropAlive, 12, 4095)
	for i = 1, #full.PropAlive do
		if full.PropAlive[i] then
			put(w, 8, checked(full.PropHealth[i], 1, 255))
		end
	end
	writeFlags(w, full.RopeIntact, 8, 255)
	put(w, 14, checked(#full.Loose, 0, links))
	local jointIds = {}
	for i = 1, #full.Loose do
		local id = checked(full.Loose[i], 1, links)
		unique(jointIds, id)
		if full.LinkAlive[id] then
			error("loose joint replaces an intact link", 2)
		end
		put(w, 14, id)
	end
	put(w, 10, #full.Piles)
	local buildings = {}
	for i = 1, #full.Piles do
		local pile = full.Piles[i]
		unique(buildings, checked(pile.Building, 1, 1023))
		put(w, 10, pile.Building)
		put(w, 8, pile.Level)
	end

	local total = math.ceil(w.Bit / 8)
	local capacity = chunkBytes - CHUNK_HEADER
	local count = checked(math.ceil(total / capacity), 1, 255)
	local chunks = table.create(count) :: { buffer }
	for i = 0, count - 1 do
		local offset = i * capacity
		local size = math.min(capacity, total - offset)
		local chunk = buffer.create(CHUNK_HEADER + size)
		local header = cursor(chunk)
		stateHeader(header, m.Kind.Full, full.MapId, full.Epoch)
		put(header, 8, full.CaptureId)
		put(header, 16, full.Seq)
		put(header, 8, i)
		put(header, 8, count)
		put(header, 32, total)
		buffer.copy(chunk, CHUNK_HEADER, w.Data, offset, size)
		chunks[i + 1] = chunk
	end
	return chunks
end

local function readChunk(b: buffer): FullChunk
	local r = stateReader(b, m.Kind.Full, CHUNK_HEADER + 1, m.MaxFullChunkBytes)
	local mapId, epoch = get(r, 8), get(r, 16)
	local capture, seq = get(r, 8), get(r, 16)
	local index, count, total = get(r, 8), get(r, 8), get(r, 32)
	local length = buffer.len(b) - CHUNK_HEADER
	local limit = m.MaxFullChunkBytes - CHUNK_HEADER
	local rest = count - 1
	if
		index >= count
		or total > captureBound(6000, 16000)
		or total < length + rest
		or total > length + rest * limit
	then
		error("invalid capture chunk dimensions", 2)
	end
	return { MapId = mapId, Epoch = epoch, CaptureId = capture, Seq = seq, Index = index, Count = count, Total = total }
end

-- Decodes one full-capture chunk header; returns ok and the result.
function m.DecodeFullChunk(b: buffer): (boolean, FullChunk | string)
	return pcall(readChunk, b)
end

local function readFull(b: buffer, pieces: number, links: number): FullState
	integer(pieces, 0, 6000)
	integer(links, 0, 16000)
	if typeof(b) ~= "buffer" or buffer.len(b) > captureBound(pieces, links) then
		error("capture size exceeds map bound", 2)
	end
	local r = cursor(b)
	local alive = readFlags(r, 13, 6000, pieces)
	local health, stage, open, group = {}, {}, {}, {}
	for i = 1, pieces do
		if alive[i] then
			health[i] = readBounded(r, 8, 1, 255)
			stage[i] = get(r, 2)
			open[i] = get(r, 1) ~= 0
			group[i] = readBounded(r, 13, 0, pieces)
		end
	end
	local linkAlive = readFlags(r, 14, 16000, links)
	local count = readBounded(r, 10, 0, math.min(pieces, 1023))
	available(r, count, 198) -- metadata, full reference, smallest pose and one member
	local bodies = table.create(count) :: { FullBody }
	local bodyIds, owned = {}, {}
	local left = pieces
	for i = 1, count do
		local bodyId = readBounded(r, 10, 1, 1023)
		unique(bodyIds, bodyId)
		local building = readBounded(r, 10, 1, 1023)
		local asleep, swinging = get(r, 1) ~= 0, get(r, 1) ~= 0
		local origin, created = readBounded(r, 13, 1, pieces), get(r, 16)
		local reference = getPose(r, nil)
		local pose = getPose(r, reference)
		local members = readIds(r, 13, 13, pieces, left, owned)
		left -= #members
		bodies[i] = {
			BodyId = bodyId,
			Building = building,
			Asleep = asleep,
			Swinging = swinging,
			OriginPiece = origin,
			CreatedSeq = created,
			Reference = reference,
			Pose = pose,
			Pieces = members
		}
	end
	membership(alive, group, owned)
	local propAlive = readFlags(r, 12, 4095, nil)
	local propHealth = {}
	for i = 1, #propAlive do
		if propAlive[i] then
			propHealth[i] = readBounded(r, 8, 1, 255)
		end
	end
	local ropes = readFlags(r, 8, 255, nil)
	local joints = readBounded(r, 14, 0, links)
	available(r, joints, 14)
	local loose = table.create(joints) :: { number }
	local jointIds = {}
	for i = 1, joints do
		local id = readBounded(r, 14, 1, links)
		if linkAlive[id] then
			error("loose joint replaces an intact link", 2)
		end
		unique(jointIds, id)
		loose[i] = id
	end
	local pileCount = get(r, 10)
	available(r, pileCount, 18)
	local piles = table.create(pileCount) :: { { Building: number, Level: number } }
	local buildings = {}
	for i = 1, pileCount do
		local id = readBounded(r, 10, 1, 1023)
		unique(buildings, id)
		piles[i] = { Building = id, Level = get(r, 8) }
	end
	finish(r)
	return {
		PieceAlive = alive,
		PieceHealth = health,
		PieceStage = stage,
		PieceOpen = open,
		PieceGroup = group,
		LinkAlive = linkAlive,
		Bodies = bodies,
		PropAlive = propAlive,
		PropHealth = propHealth,
		RopeIntact = ropes,
		Loose = loose,
		Piles = piles
	}
end

-- Decodes a joined full-capture payload; returns ok and the result.
function m.DecodeFull(joined: buffer, pieceCount: number, linkCount: number): (boolean, FullState | string)
	return pcall(readFull, joined, pieceCount, linkCount)
end

local function assembleFull(chunks: { buffer }, pieces: number, links: number): Full
	integer(pieces, 0, 6000)
	integer(links, 0, 16000)
	integer(#chunks, 1, 255)
	local first = readChunk(chunks[1])
	if first.Count ~= #chunks or first.Total > captureBound(pieces, links) then
		error("incomplete/oversized capture", 2)
	end
	local ordered = table.create(first.Count) :: { buffer }
	local total = 0
	for i = 1, #chunks do
		local b = chunks[i]
		local h = if i == 1 then first else readChunk(b)
		if
			h.MapId ~= first.MapId
			or h.Epoch ~= first.Epoch
			or h.CaptureId ~= first.CaptureId
			or h.Seq ~= first.Seq
			or h.Count ~= first.Count
			or h.Total ~= first.Total
			or ordered[h.Index + 1] ~= nil
		then
			error("mixed or duplicate capture chunk", 2)
		end
		ordered[h.Index + 1] = b
		total += buffer.len(b) - CHUNK_HEADER
	end
	if total ~= first.Total then
		error("invalid joined capture size", 2)
	end
	local joined = buffer.create(total)
	local offset = 0
	for _, b in ordered do
		local length = buffer.len(b) - CHUNK_HEADER
		buffer.copy(joined, offset, b, CHUNK_HEADER, length)
		offset += length
	end
	local full = readFull(joined, pieces, links) :: Full
	full.MapId, full.Epoch, full.CaptureId, full.Seq = first.MapId, first.Epoch, first.CaptureId, first.Seq
	return full
end

-- Validates, orders and decodes the chunks of one full capture; returns ok and the result.
function m.AssembleFull(chunks: { buffer }, pieceCount: number, linkCount: number): (boolean, Full | string)
	return pcall(assembleFull, chunks, pieceCount, linkCount)
end

-- Each descriptor names the leading scalar fields of its journal row in wire order.
local pieceField = { 13, 1, 6000 }
local linkField = { 14, 1, 16000 }
local bodyField = { 10, 1, 1023 }
local propField = { 12, 1, 4095 }
local causeField = { 3, 0, 7 }
local healthField = { 8, 1, 255 }
local flagField = { 1, 0, 1 }
type DeltaLayout = {
	Fields: { { number } },
	ListSlot: number?,
	CountBits: number?,
	Id: { number }?,
	WithPose: boolean?,
	WithSwing: boolean?,
}
local deltaLayouts: { DeltaLayout } = {
	{ Fields = { pieceField, healthField, { 2, 0, 3 } } }, -- PieceHealth
	{ Fields = { pieceField, causeField } }, -- PieceDestroyed
	{ Fields = { pieceField, flagField } }, -- PieceOpen
	{ Fields = { linkField, causeField } }, -- LinkBroken
	{ Fields = { pieceField, pieceField }, ListSlot = 3, CountBits = 13, Id = pieceField },
	{ Fields = { bodyField, bodyField }, WithSwing = true, ListSlot = 3, CountBits = 13, Id = pieceField },
	{ Fields = { bodyField, bodyField }, WithPose = true, ListSlot = 3, CountBits = 13, Id = pieceField },
	{ Fields = { bodyField, flagField }, WithPose = true }, -- BodyRef
	{ Fields = { bodyField, causeField } }, -- BodyRemoved
	{ Fields = { propField, healthField } }, -- PropHealth
	{ Fields = { propField, causeField } }, -- PropDestroyed
	{ Fields = { { 8, 1, 255 } } }, -- RopeCut
	{ Fields = {}, ListSlot = 1, CountBits = 8, Id = linkField },
	{ Fields = {}, ListSlot = 1, CountBits = 8, Id = linkField },
	{ Fields = { bodyField, { 8, 0, 255 } } } -- Pile
}

local function deltaLimit(field: { number }, pieces: number, links: number): number
	if field == pieceField then
		return pieces
	end
	if field == linkField then
		return links
	end
	return field[3]
end

local function deltaHeader(d: Delta, seq: number, bytes: number): Cursor
	local w = growing(bytes)
	stateHeader(w, m.Kind.Delta, d.MapId, d.Epoch)
	put(w, 16, seq)
	put(w, 24, d.Time)
	return w
end

local function endDelta(w: Cursor): buffer
	put(w, 4, 0)
	return bufferPrefix(w.Data, math.ceil(w.Bit / 8))
end

-- Each complete datagram consumes a separate sequence; consumers advance by #output.
function m.EncodeDelta(d: Delta, maxBytes: number): { buffer }
	integer(maxBytes, DELTA_HEADER + 1, m.MaxDeltaBytes)
	local ops = d.Ops
	if #ops % 4 ~= 0 then
		error("incomplete delta row", 2)
	end
	local seq = d.Seq
	local w = deltaHeader(d, seq, maxBytes)
	local output = {}
	for index = 1, #ops, 4 do
		local op = checked(ops[index], 1, #deltaLayouts)
		local row = (index + 3) / 4
		local spec = deltaLayouts[op]
		local bits = 4 + (if spec.WithPose then 93 else 0) + (if spec.WithSwing then 1 else 0)
		for _, field in spec.Fields do
			bits += field[1]
		end
		local list
		if spec.ListSlot then
			list = d.Lists[checked(ops[index + spec.ListSlot], 1, #d.Lists)]
			local countBits, id = spec.CountBits :: number, spec.Id :: { number }
			integer(#list, 1, math.min(2 ^ countBits - 1, id[3]))
			bits += countBits + id[1] * #list
		end
		if DELTA_HEADER * 8 + bits + 4 > w.Limit then
			error("delta record exceeds budget; send Full", 2)
		end
		if w.Bit + bits + 4 > w.Limit then
			table.insert(output, endDelta(w))
			seq = (seq + 1) % 65536
			w = deltaHeader(d, seq, maxBytes)
		end
		put(w, 4, op)
		for slot, field in spec.Fields do
			put(w, field[1], checked(ops[index + slot], field[2], field[3]))
		end
		if (op == 5 or op == 7) and ops[index + 1] == ops[index + 2] then
			error("split repeats parent id", 2)
		end
		if spec.WithSwing then
			local flags = d.Swinging
			put(w, 1, if flags and flags[row] ~= nil then booleanBit(flags[row]) else 0)
		end
		if spec.WithPose then
			local poses = d.Poses
			if not poses or not poses[row] then
				error("delta row lacks pose", 2)
			end
			putPose(w, poses[row], nil)
		end
		if list then
			local id = spec.Id :: { number }
			writeIds(w, list, spec.CountBits :: number, id[1], id[3], nil)
		end
	end
	table.insert(output, endDelta(w))
	return output
end

local function readDelta(b: buffer, pieces: number, links: number): Delta
	integer(pieces, 0, 6000)
	integer(links, 0, 16000)
	local r = stateReader(b, m.Kind.Delta, DELTA_HEADER + 1, m.MaxDeltaBytes)
	local mapId, epoch = get(r, 8), get(r, 16)
	local seq, time = get(r, 16), get(r, 24)
	local ops, lists, poses, swinging = {}, {}, {}, {}
	local row = 0
	while true do
		local op = get(r, 4)
		if op == 0 then
			break
		end
		row += 1
		local index = #ops + 1
		ops[index], ops[index + 1], ops[index + 2], ops[index + 3] = op, 0, 0, 0
		local spec = deltaLayouts[op]
		for slot, field in spec.Fields do
			ops[index + slot] = readBounded(r, field[1], field[2], deltaLimit(field, pieces, links))
		end
		if (op == 5 or op == 7) and ops[index + 1] == ops[index + 2] then
			error("split repeats parent id", 2)
		end
		if spec.WithSwing then
			swinging[row] = get(r, 1) ~= 0
		end
		if spec.WithPose then
			poses[row] = getPose(r, nil)
		end
		if spec.ListSlot then
			local id = spec.Id :: { number }
			table.insert(lists, readIds(r, spec.CountBits :: number, id[1], deltaLimit(id, pieces, links), nil, nil))
			ops[index + spec.ListSlot] = #lists
		end
	end
	finish(r)
	return { MapId = mapId, Epoch = epoch, Seq = seq, Time = time, Ops = ops, Lists = lists, Poses = poses, Swinging = swinging }
end

-- Decodes a delta datagram; returns ok and the result.
function m.DecodeDelta(b: buffer, pieceCount: number, linkCount: number): (boolean, Delta | string)
	return pcall(readDelta, b, pieceCount, linkCount)
end

-- Writes the pose packet header at the start of the target buffer.
function m.EncodePoseHeader(
	target: buffer,
	mapId: number,
	epoch: number,
	relSeq: number,
	poseSeq: number,
	time: number,
	blocks: number
): ()
	local w = cursor(target)
	stateHeader(w, m.Kind.Pose, mapId, epoch)
	put(w, 16, relSeq)
	put(w, 16, poseSeq)
	put(w, 24, time)
	put(w, 8, blocks)
end

-- bodies, poses and refs are parallel arrays. A missing reference forces a full pose.
function m.EncodePoseBlock(
	target: buffer,
	bit: number,
	building: number,
	bodies: { number },
	poses: { Pose },
	refs: { Pose }
): number
	if bit % 8 ~= 0 or #poses ~= #bodies then
		error("invalid pose block inputs", 2)
	end
	local w = cursor(target, bit)
	w.Limit = math.min(w.Limit, m.MaxPoseBytes * 8)
	put(w, 10, checked(building, 1, 1023))
	put(w, 6, checked(#bodies, 1, 63))
	local seen = {}
	for i = 1, #bodies do
		local id = checked(bodies[i], 1, 1023)
		unique(seen, id)
		put(w, 10, id)
		putPose(w, poses[i], refs[i])
	end
	put(w, (8 - w.Bit % 8) % 8, 0)
	return w.Bit
end

local function readPosePacket(b: buffer): PosePacket
	local r = stateReader(b, m.Kind.Pose, POSE_HEADER, m.MaxPoseBytes)
	local mapId, epoch = get(r, 8), get(r, 16)
	local relSeq, poseSeq, time = get(r, 16), get(r, 16), get(r, 24)
	local blocks = get(r, 8)
	available(r, blocks, 56) -- 16-bit block header + 38-bit smallest body, byte aligned
	local buildings, bodies, small, poses, seen = {}, {}, {}, {}, {}
	local total = 0
	for _ = 1, blocks do
		local building = readBounded(r, 10, 1, 1023)
		local count = readBounded(r, 6, 1, 63)
		available(r, count, 38)
		for _ = 1, count do
			total += 1
			local id = readBounded(r, 10, 1, 1023)
			unique(seen, id)
			buildings[total], bodies[total] = building, id
			poses[total], small[total] = getPoseFields(r)
		end
		if get(r, (8 - r.Bit % 8) % 8) ~= 0 then
			error("nonzero pose block padding", 2)
		end
	end
	finish(r)
	return {
		MapId = mapId,
		Epoch = epoch,
		RelSeq = relSeq,
		PoseSeq = poseSeq,
		Time = time,
		Count = total,
		Building = buildings,
		Body = bodies,
		Small = small,
		Poses = poses
	}
end

-- Decodes a pose packet; returns ok and the result.
function m.DecodePose(b: buffer): (boolean, PosePacket | string)
	return pcall(readPosePacket, b)
end

return table.freeze(m)
