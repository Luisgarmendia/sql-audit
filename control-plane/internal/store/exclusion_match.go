package store

import (
	"database/sql/driver"
	"fmt"
	"strings"
	"sync"
	"unicode"
	"unicode/utf16"
	"unicode/utf8"

	"golang.org/x/text/unicode/norm"
	"golang.org/x/text/width"
	"modernc.org/sqlite"
)

// How the server decides whether an exclusion condition matches. The agent
// compares under Latin1_General_CI_AS (agent-core/src/exclusions.rs): case,
// width and kana insensitive, accent sensitive. That collation cannot be copied
// exactly, so several readings of both texts are tried and any one matching
// counts: the server may report more hidden events than the agent hides.

// exclusionMatchFunc is exclusionMatch(object, pattern, value) in SQL.
const exclusionMatchFunc = "sqlaudit_exclusion_match"

func init() {
	_ = sqlite.RegisterDeterministicScalarFunction(exclusionMatchFunc, 3,
		func(_ *sqlite.FunctionContext, args []driver.Value) (driver.Value, error) {
			object, _ := args[0].(int64)
			pattern, _ := args[1].(string)
			var value string
			switch v := args[2].(type) {
			case nil:
			case string:
				value = v
			case []byte:
				value = string(v)
			default:
				value = fmt.Sprint(v)
			}
			if exclusionMatch(object == 1, pattern, value) {
				return int64(1), nil
			}
			return int64(0), nil
		})
}

// exclusionMatch reports whether the glob pattern matches value, both trimmed
// as the agent trims them. For an object the bare name of "schema.object" is
// also tried.
func exclusionMatch(object bool, pattern, value string) bool {
	p, v := strings.TrimSpace(pattern), strings.Trim(value, " ")
	// The agent ignores a rule with an empty pattern.
	if p == "" {
		return false
	}
	c := compileExclusionPattern(p)
	if c.match(v) {
		return true
	}
	for i := 0; object && i < len(v); i++ {
		if v[i] == '.' && c.match(v[i+1:]) {
			return true
		}
	}
	return false
}

// reading is one way of turning text into the characters compared.
type reading struct {
	form    norm.Form
	expand  bool // ß, æ and œ as two letters
	units   bool // UTF-16 code units: "?" is half a supplementary character
	dropped bool // supplementary and format characters carry no weight
}

var readings = [...]reading{
	{form: norm.NFC},
	{form: norm.NFD},
	{form: norm.NFC, expand: true},
	{form: norm.NFC, units: true},
	{form: norm.NFC, dropped: true},
}

var expansions = strings.NewReplacer("ß", "ss", "ẞ", "ss", "æ", "ae", "Æ", "ae", "œ", "oe", "Œ", "oe")

func foldCollation(r rune) rune {
	// The dotted and dotless i are letters of their own.
	if r != 'İ' && r != 'ı' {
		r = unicode.ToLower(unicode.ToUpper(r))
	}
	// Hiragana compares as katakana.
	if (r >= 'ぁ' && r <= 'ゖ') || r == 'ゝ' || r == 'ゞ' {
		r += 'ァ' - 'ぁ'
	}
	return r
}

func (rd reading) runes(s string) []rune {
	if rd.expand {
		s = expansions.Replace(s)
	}
	s = rd.form.String(width.Fold.String(s))
	out := make([]rune, 0, len(s))
	for _, r := range s {
		if rd.dropped && (r > 0xFFFF || unicode.Is(unicode.Cf, r)) {
			continue
		}
		r = foldCollation(r)
		if rd.units && r > 0xFFFF {
			hi, lo := utf16.EncodeRune(r)
			out = append(out, hi, lo)
			continue
		}
		out = append(out, r)
	}
	return out
}

// glob reads the literal runs of a parsed pattern; wildcards stay as they are.
func (rd reading) glob(toks []globTok) []globTok {
	out := make([]globTok, 0, len(toks))
	var run []rune
	flush := func() {
		for _, r := range rd.runes(string(run)) {
			out = append(out, globTok{kind: 'l', lit: r})
		}
		run = run[:0]
	}
	for _, t := range toks {
		if t.kind == 'l' {
			run = append(run, t.lit)
			continue
		}
		flush()
		out = append(out, t)
	}
	flush()
	return out
}

type exclusionPattern struct {
	ascii bool
	globs [len(readings)][]globTok
}

// The cache saves parsing a pattern once per row. Previews send arbitrary
// patterns, so it is emptied when it grows past its bound.
const maxCompiledPatterns = 4 * MaxExclusionParams

var (
	compiledMu sync.RWMutex
	compiled   = map[string]*exclusionPattern{}
)

func compileExclusionPattern(p string) *exclusionPattern {
	compiledMu.RLock()
	c := compiled[p]
	compiledMu.RUnlock()
	if c != nil {
		return c
	}
	c = &exclusionPattern{ascii: isASCII(p)}
	toks := parseGlob(p)
	for i, rd := range readings {
		c.globs[i] = rd.glob(toks)
	}
	compiledMu.Lock()
	defer compiledMu.Unlock()
	if len(compiled) >= maxCompiledPatterns {
		clear(compiled)
	}
	compiled[p] = c
	return c
}

func isASCII(s string) bool {
	for i := 0; i < len(s); i++ {
		if s[i] >= utf8.RuneSelf {
			return false
		}
	}
	return true
}

func (c *exclusionPattern) match(v string) bool {
	// Between ASCII texts every reading is the first one with ASCII case.
	if c.ascii && isASCII(v) {
		var buf [128]rune
		rs := buf[:0]
		for i := 0; i < len(v); i++ {
			b := v[i]
			if b >= 'A' && b <= 'Z' {
				b += 'a' - 'A'
			}
			rs = append(rs, rune(b))
		}
		return globMatch(c.globs[0], rs)
	}
	for i, rd := range readings {
		if globMatch(c.globs[i], rd.runes(v)) {
			return true
		}
	}
	return false
}
