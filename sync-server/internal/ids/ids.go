// Package ids validates and generates the opaque identifiers used on the wire.
//
// Identifiers use lowercase hexadecimal. Account, device, vault, commit, and pairing IDs encode 16 bytes. Chunk, revision, and file keys encode 32 bytes. Use `Brief` for IDs in logs.
package ids

import (
	"crypto/rand"
	"encoding/hex"
)

const (
	ShortLen = 32 // hex characters of a 16-byte id
	LongLen  = 64 // hex characters of a 32-byte id
)

func isHex(s string, n int) bool {
	if len(s) != n {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'f') {
			return false
		}
	}
	return true
}

// Short reports whether s is a 16-byte lowercase hex id.
func Short(s string) bool { return isHex(s, ShortLen) }

// Long reports whether s is a 32-byte lowercase hex id.
func Long(s string) bool { return isHex(s, LongLen) }

// New returns a random 16-byte id.
func New() string {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		panic("crypto/rand failed: " + err.Error())
	}
	return hex.EncodeToString(b[:])
}

// Token returns a random 32-byte secret, hex encoded.
func Token() string {
	var b [32]byte
	if _, err := rand.Read(b[:]); err != nil {
		panic("crypto/rand failed: " + err.Error())
	}
	return hex.EncodeToString(b[:])
}

// Brief truncates an id for logs so full identifiers are never logged.
func Brief(s string) string {
	if len(s) > 8 {
		return s[:8]
	}
	return s
}
