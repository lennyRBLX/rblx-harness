--!strict
-- Turns the IATA airport code from game.ServerRegion (e.g. "IAD", "LHR") into the
-- "[US] Ashburn, VA" style the server list already shows.
-- Roblox adds data centers over time: an unknown code shows as "[??] XYZ" and warns
-- once, so add it below when it turns up. The codes in use are listed by Open Cloud:
-- GET /server-management/v1/universes/{universeId}/places/{placeId}/game-servers:filter-options?Filter=ServerRegion

export type Location = { Country: string, City: string, Region: string }

const function location(country: string, city: string, region: string): Location
	return table.freeze({ Country = country, City = city, Region = region })
end

const Airports: { [string]: Location } = table.freeze({
	-- United States
	IAD = location("US", "Ashburn", "VA"),
	ASH = location("US", "Ashburn", "VA"), -- Roblox's own code, seen live 2026-11-19
	DCA = location("US", "Washington", "DC"),
	EWR = location("US", "Secaucus", "NJ"),
	JFK = location("US", "New York", "NY"),
	LGA = location("US", "New York", "NY"),
	BOS = location("US", "Boston", "MA"),
	ATL = location("US", "Atlanta", "GA"),
	MIA = location("US", "Miami", "FL"),
	ORD = location("US", "Chicago", "IL"),
	CHI = location("US", "Chicago", "IL"), -- metro code, seen live 2026-11-19
	CMH = location("US", "Columbus", "OH"),
	DFW = location("US", "Dallas", "TX"),
	IAH = location("US", "Houston", "TX"),
	DEN = location("US", "Denver", "CO"),
	PHX = location("US", "Phoenix", "AZ"),
	LAS = location("US", "Las Vegas", "NV"),
	SLC = location("US", "Salt Lake City", "UT"),
	LAX = location("US", "Los Angeles", "CA"),
	SJC = location("US", "San Jose", "CA"),
	SFO = location("US", "San Francisco", "CA"),
	SEA = location("US", "Seattle", "WA"),
	PDX = location("US", "Portland", "OR"),

	-- Canada and Latin America
	YYZ = location("CA", "Toronto", "ON"),
	YUL = location("CA", "Montreal", "QC"),
	YVR = location("CA", "Vancouver", "BC"),
	MEX = location("MX", "Mexico City", "CDMX"),
	QRO = location("MX", "Queretaro", "QRO"),
	GRU = location("BR", "Sao Paulo", "SP"),
	GIG = location("BR", "Rio de Janeiro", "RJ"),
	EZE = location("AR", "Buenos Aires", "BA"),
	BUE = location("AR", "Buenos Aires", "BA"), -- metro code, seen live 2026-11-19
	SCL = location("CL", "Santiago", "RM"),
	LIM = location("PE", "Lima", "LIM"),
	BOG = location("CO", "Bogota", "DC"),

	-- Europe
	LHR = location("GB", "London", "ENG"),
	LON = location("GB", "London", "ENG"),
	MAN = location("GB", "Manchester", "ENG"),
	DUB = location("IE", "Dublin", "L"),
	AMS = location("NL", "Amsterdam", "NH"),
	FRA = location("DE", "Frankfurt", "HE"),
	MUC = location("DE", "Munich", "BY"),
	CDG = location("FR", "Paris", "IDF"),
	MRS = location("FR", "Marseille", "PAC"),
	MAD = location("ES", "Madrid", "MD"),
	LIS = location("PT", "Lisbon", "11"),
	MXP = location("IT", "Milan", "LOM"),
	FCO = location("IT", "Rome", "LAZ"),
	ZRH = location("CH", "Zurich", "ZH"),
	VIE = location("AT", "Vienna", "9"),
	WAW = location("PL", "Warsaw", "14"),
	PRG = location("CZ", "Prague", "10"),
	ARN = location("SE", "Stockholm", "AB"),
	CPH = location("DK", "Copenhagen", "84"),
	OSL = location("NO", "Oslo", "03"),
	HEL = location("FI", "Helsinki", "18"),
	ATH = location("GR", "Athens", "I"),
	IST = location("TR", "Istanbul", "34"),

	-- Middle East and Africa
	TLV = location("IL", "Tel Aviv", "TA"),
	DXB = location("AE", "Dubai", "DU"),
	BAH = location("BH", "Manama", "13"),
	JNB = location("ZA", "Johannesburg", "GP"),
	CPT = location("ZA", "Cape Town", "WC"),

	-- Asia
	NRT = location("JP", "Tokyo", "13"),
	HND = location("JP", "Tokyo", "13"),
	KIX = location("JP", "Osaka", "27"),
	ICN = location("KR", "Seoul", "11"),
	HKG = location("HK", "Hong Kong", "HK"),
	TPE = location("TW", "Taipei", "TPE"),
	SIN = location("SG", "Singapore", "SG"),
	KUL = location("MY", "Kuala Lumpur", "14"),
	CGK = location("ID", "Jakarta", "JK"),
	BKK = location("TH", "Bangkok", "10"),
	MNL = location("PH", "Manila", "00"),
	BOM = location("IN", "Mumbai", "MH"),
	DEL = location("IN", "Delhi", "DL"),
	MAA = location("IN", "Chennai", "TN"),

	-- Oceania
	SYD = location("AU", "Sydney", "NSW"),
	MEL = location("AU", "Melbourne", "VIC"),
	CBR = location("AU", "Canberra", "ACT"),
	PER = location("AU", "Perth", "WA"),
	AKL = location("NZ", "Auckland", "AUK")
})
const Warned: { [string]: boolean } = {}

const m = {}

-- functions
-- Returns the location for an airport code, if known.
function m:Get(code: string): Location?
	return Airports[string.upper(code)]
end

-- "IAD" -> "[US] Ashburn, VA"; an unknown code -> "[??] XYZ".
function m:Format(code: string): string
	const normalizedCode = string.upper(code)
	const region = Airports[normalizedCode]
	if region then
		return `[{region.Country}] {region.City}, {region.Region}`
	end

	if not Warned[normalizedCode] then
		Warned[normalizedCode] = true
		warn(`[ServerRegion] No region for airport code {normalizedCode}; add it to ServerRegion.`)
	end
	return `[??] {normalizedCode}`
end

return table.freeze(m)
