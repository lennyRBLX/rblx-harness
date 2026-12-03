-- Jest configuration for the package tests.
type Config = {
	testMatch: { string },
	testPathIgnorePatterns: { string },
	injectGlobals: boolean,
}

-- Returns the Jest test match and ignore settings.
return function(): Config
	return {
		testMatch = { "**/*.spec" },
		testPathIgnorePatterns = { "/_Index/" },
		injectGlobals = false,
	}
end
