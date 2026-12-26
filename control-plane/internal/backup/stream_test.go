package backup

import (
	"bytes"
	"encoding/binary"
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func testCryptoParams(t *testing.T, chunkSize int) {
	t.Helper()
	t.Cleanup(UseCheapKDFForTests())
	if chunkSize > 0 {
		t.Cleanup(UseChunkSizeForTests(chunkSize))
	}
}

func testPlain(n int) []byte {
	out := make([]byte, n)
	for i := range out {
		out[i] = byte(i*31 + 7)
	}
	return out
}

func writeBytesFile(t *testing.T, path string, data []byte) {
	t.Helper()
	if err := os.WriteFile(path, data, 0o600); err != nil {
		t.Fatal(err)
	}
}

type testV2Record struct {
	start        int
	payloadStart int
	end          int
	length       int
	final        bool
}

func parseTestV2Records(t *testing.T, enc []byte) (int, []testV2Record) {
	t.Helper()
	if !IsEncrypted(enc) || len(enc) < len(magic)+3 {
		t.Fatalf("not an encrypted file")
	}
	if enc[len(magic)] != formatVersionV2 {
		t.Fatalf("version = %d, want %d", enc[len(magic)], formatVersionV2)
	}
	saltLen := int(enc[len(magic)+2])
	headerLen := len(magic) + 3 + saltLen + 9 + nonceSize
	if len(enc) < headerLen {
		t.Fatalf("truncated before chunks: %d < %d", len(enc), headerLen)
	}
	pos := headerLen
	var recs []testV2Record
	for pos < len(enc) {
		if len(enc)-pos < 5 {
			t.Fatalf("truncated record header at %d", pos)
		}
		start := pos
		flags := enc[pos]
		length := int(binary.BigEndian.Uint32(enc[pos+1 : pos+5]))
		payloadStart := pos + 5
		end := payloadStart + length + gcmTagSize
		if end > len(enc) {
			t.Fatalf("truncated record at %d: end %d > %d", pos, end, len(enc))
		}
		recs = append(recs, testV2Record{
			start: start, payloadStart: payloadStart, end: end,
			length: length, final: flags&1 != 0,
		})
		pos = end
		if flags&1 != 0 {
			break
		}
	}
	if pos != len(enc) {
		t.Fatalf("records end at %d, file len %d", pos, len(enc))
	}
	return headerLen, recs
}

func TestDefaultChunkSize(t *testing.T) {
	if ChunkSize != 1<<20 {
		t.Fatalf("ChunkSize = %d, want 1 MiB", ChunkSize)
	}
}

func TestEncryptFileDecryptFileV2RoundTrip(t *testing.T) {
	testCryptoParams(t, 16)
	for _, size := range []int{0, 1, 15, 16, 17, 32, 48, 100} {
		t.Run("size "+itoaTest(size), func(t *testing.T) {
			dir := t.TempDir()
			plain := testPlain(size)
			plainPath := filepath.Join(dir, "plain.zip")
			writeBytesFile(t, plainPath, plain)
			encPath := filepath.Join(dir, "out.sqlbackup")
			if err := EncryptFile(plainPath, encPath, testPass); err != nil {
				t.Fatalf("EncryptFile: %v", err)
			}
			enc, err := os.ReadFile(encPath)
			if err != nil {
				t.Fatal(err)
			}
			if !IsEncrypted(enc) {
				t.Fatal("IsEncrypted = false")
			}
			// Tiny plaintexts (e.g. one byte) can appear by chance in the random
			// salt, nonce, or GCM tags, making a whole-file search flaky. Only
			// assert containment where a chance match is negligible; the
			// round-trip checks below still verify the exact decrypted payload.
			if len(plain) >= 8 && bytes.Contains(enc, plain) {
				t.Fatal("ciphertext contains plaintext")
			}
			_, recs := parseTestV2Records(t, enc)
			if len(recs) == 0 || !recs[len(recs)-1].final || recs[len(recs)-1].length != 0 {
				t.Fatalf("last record = %+v, want final empty chunk", recs[len(recs)-1])
			}
			outPath := filepath.Join(dir, "out.zip")
			if err := DecryptFile(encPath, outPath, testPass); err != nil {
				t.Fatalf("DecryptFile: %v", err)
			}
			got, err := os.ReadFile(outPath)
			if err != nil {
				t.Fatal(err)
			}
			if !bytes.Equal(got, plain) {
				t.Fatalf("round trip mismatch: got %d bytes, want %d", len(got), len(plain))
			}
			gotMem, err := Decrypt(enc, testPass)
			if err != nil {
				t.Fatalf("in-memory Decrypt v2: %v", err)
			}
			if !bytes.Equal(gotMem, plain) {
				t.Fatal("in-memory v2 round trip mismatch")
			}
			encPath2 := filepath.Join(dir, "out2.sqlbackup")
			if err := EncryptFile(plainPath, encPath2, testPass); err != nil {
				t.Fatal(err)
			}
			enc2, err := os.ReadFile(encPath2)
			if err != nil {
				t.Fatal(err)
			}
			if bytes.Equal(enc, enc2) {
				t.Fatal("two encryptions are identical")
			}
		})
	}
}

func TestDecryptFileV1Compatibility(t *testing.T) {
	t.Cleanup(UseCheapKDFForTests())
	plain := []byte("PK\x03\x04 legacy v1 backup payload")
	enc, err := Encrypt(plain, testPass)
	if err != nil {
		t.Fatalf("Encrypt: %v", err)
	}
	if enc[len(magic)] != formatVersionV1 {
		t.Fatalf("Encrypt version = %d, want %d", enc[len(magic)], formatVersionV1)
	}
	dir := t.TempDir()
	encPath := filepath.Join(dir, "v1.sqlbackup")
	writeBytesFile(t, encPath, enc)
	outPath := filepath.Join(dir, "out.zip")
	if err := DecryptFile(encPath, outPath, testPass); err != nil {
		t.Fatalf("DecryptFile v1: %v", err)
	}
	got, err := os.ReadFile(outPath)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, plain) {
		t.Fatal("v1 round trip mismatch")
	}
	badOut := filepath.Join(dir, "bad.zip")
	if err := DecryptFile(encPath, badOut, "wrong passphrase!"); !errors.Is(err, ErrWrongPassphrase) {
		t.Fatalf("v1 wrong passphrase err = %v, want ErrWrongPassphrase", err)
	}
	if _, err := os.Stat(badOut); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("failed decrypt left output: %v", err)
	}
}

func TestIsEncryptedFile(t *testing.T) {
	dir := t.TempDir()
	encPath := filepath.Join(dir, "enc")
	writeBytesFile(t, encPath, append([]byte(magic), 1, 0, 0))
	ok, err := IsEncryptedFile(encPath)
	if err != nil || !ok {
		t.Fatalf("IsEncryptedFile(encrypted) = %v, %v; want true, nil", ok, err)
	}
	plainPath := filepath.Join(dir, "plain")
	writeBytesFile(t, plainPath, []byte("PK\x03\x04 plain zip"))
	ok, err = IsEncryptedFile(plainPath)
	if err != nil || ok {
		t.Fatalf("IsEncryptedFile(plain) = %v, %v; want false, nil", ok, err)
	}
	shortPath := filepath.Join(dir, "short")
	writeBytesFile(t, shortPath, []byte("short"))
	ok, err = IsEncryptedFile(shortPath)
	if err != nil || ok {
		t.Fatalf("IsEncryptedFile(short) = %v, %v; want false, nil", ok, err)
	}
}

func TestDecryptFileV2RejectsCorruptionTruncationReordering(t *testing.T) {
	const chunk = 16
	testCryptoParams(t, chunk)
	plain := testPlain(64)
	dir := t.TempDir()
	plainPath := filepath.Join(dir, "plain.zip")
	writeBytesFile(t, plainPath, plain)
	encPath := filepath.Join(dir, "good.sqlbackup")
	if err := EncryptFile(plainPath, encPath, testPass); err != nil {
		t.Fatal(err)
	}
	enc, err := os.ReadFile(encPath)
	if err != nil {
		t.Fatal(err)
	}
	headerLen, recs := parseTestV2Records(t, enc)
	if len(recs) < 4 {
		t.Fatalf("records = %d, need multiple chunks", len(recs))
	}

	checkRejects := func(t *testing.T, path string) {
		t.Helper()
		outPath := filepath.Join(t.TempDir(), "out.zip")
		err := DecryptFile(path, outPath, testPass)
		if !errors.Is(err, ErrWrongPassphrase) {
			t.Fatalf("err = %v, want ErrWrongPassphrase", err)
		}
		if _, statErr := os.Stat(outPath); !errors.Is(statErr, os.ErrNotExist) {
			t.Fatalf("failed decrypt left output: %v", statErr)
		}
	}
	checkRejectsWithPass := func(t *testing.T, path, pass string) {
		t.Helper()
		outPath := filepath.Join(t.TempDir(), "out.zip")
		err := DecryptFile(path, outPath, pass)
		if !errors.Is(err, ErrWrongPassphrase) {
			t.Fatalf("err = %v, want ErrWrongPassphrase", err)
		}
		if _, statErr := os.Stat(outPath); !errors.Is(statErr, os.ErrNotExist) {
			t.Fatalf("failed decrypt left output: %v", statErr)
		}
	}

	t.Run("wrong passphrase", func(t *testing.T) {
		checkRejectsWithPass(t, encPath, "another passphrase!")
	})

	for _, idx := range []int{0, len(recs) / 2, len(recs) - 1} {
		idx := idx
		t.Run("corrupt chunk "+itoaTest(idx), func(t *testing.T) {
			bad := append([]byte(nil), enc...)
			rec := recs[idx]
			pos := rec.payloadStart + rec.length/2
			if pos >= rec.end {
				pos = rec.payloadStart
			}
			bad[pos] ^= 0x01
			path := filepath.Join(t.TempDir(), "bad.sqlbackup")
			writeBytesFile(t, path, bad)
			checkRejects(t, path)
		})
	}

	t.Run("corrupt header salt", func(t *testing.T) {
		bad := append([]byte(nil), enc...)
		bad[len(magic)+3] ^= 0x01
		path := filepath.Join(t.TempDir(), "bad.sqlbackup")
		writeBytesFile(t, path, bad)
		checkRejects(t, path)
	})

	t.Run("hostile kdf params", func(t *testing.T) {
		bad := append([]byte(nil), enc...)
		saltLen := int(bad[len(magic)+2])
		memOff := len(magic) + 3 + saltLen + 4
		bad[memOff], bad[memOff+1], bad[memOff+2], bad[memOff+3] = 0x40, 0, 0, 0
		path := filepath.Join(t.TempDir(), "bad.sqlbackup")
		writeBytesFile(t, path, bad)
		outPath := filepath.Join(t.TempDir(), "out.zip")
		err := DecryptFile(path, outPath, testPass)
		if err == nil || errors.Is(err, ErrWrongPassphrase) {
			t.Fatalf("err = %v, want invalid kdf parameters", err)
		}
		if _, statErr := os.Stat(outPath); !errors.Is(statErr, os.ErrNotExist) {
			t.Fatalf("failed decrypt left output: %v", statErr)
		}
	})

	t.Run("chunk length out of bounds", func(t *testing.T) {
		bad := append([]byte(nil), enc...)
		start := recs[0].start
		bad[start+1], bad[start+2], bad[start+3], bad[start+4] = 0xff, 0xff, 0xff, 0xff
		path := filepath.Join(t.TempDir(), "bad.sqlbackup")
		writeBytesFile(t, path, bad)
		checkRejects(t, path)
	})

	t.Run("invalid chunk flags", func(t *testing.T) {
		bad := append([]byte(nil), enc...)
		bad[recs[0].start] = 0x02
		path := filepath.Join(t.TempDir(), "bad.sqlbackup")
		writeBytesFile(t, path, bad)
		checkRejects(t, path)
	})

	t.Run("swapped chunks", func(t *testing.T) {
		bad := append([]byte(nil), enc...)
		a := append([]byte(nil), enc[recs[0].start:recs[0].end]...)
		b := append([]byte(nil), enc[recs[1].start:recs[1].end]...)
		copy(bad[recs[0].start:recs[0].end], b)
		copy(bad[recs[1].start:recs[1].end], a)
		path := filepath.Join(t.TempDir(), "bad.sqlbackup")
		writeBytesFile(t, path, bad)
		checkRejects(t, path)
	})

	t.Run("replayed chunk", func(t *testing.T) {
		bad := append([]byte(nil), enc...)
		copy(bad[recs[1].start:recs[1].end], enc[recs[0].start:recs[0].end])
		path := filepath.Join(t.TempDir(), "bad.sqlbackup")
		writeBytesFile(t, path, bad)
		checkRejects(t, path)
	})

	for name, cut := range map[string]int{
		"missing final tag byte":   len(enc) - 1,
		"missing final ciphertext": len(enc) - gcmTagSize,
		"middle":                   len(enc) / 2,
		"inside first record":      headerLen + 3,
		"no chunks":                headerLen,
	} {
		cut := cut
		t.Run("truncated "+name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "bad.sqlbackup")
			writeBytesFile(t, path, enc[:cut])
			checkRejects(t, path)
		})
	}

	for name, suffix := range map[string][]byte{
		"one byte":         {0},
		"trailing payload": []byte("trailing"),
	} {
		suffix := suffix
		t.Run("trailing "+name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "bad.sqlbackup")
			writeBytesFile(t, path, append(append([]byte(nil), enc...), suffix...))
			checkRejects(t, path)
		})
	}
}

func TestEncryptDecryptFileStreamsManyChunks(t *testing.T) {
	const chunk = 4096
	testCryptoParams(t, chunk)
	plain := testPlain(10*chunk + 123)
	dir := t.TempDir()
	plainPath := filepath.Join(dir, "plain.zip")
	writeBytesFile(t, plainPath, plain)
	encPath := filepath.Join(dir, "stream.sqlbackup")
	if err := EncryptFile(plainPath, encPath, testPass); err != nil {
		t.Fatalf("EncryptFile: %v", err)
	}
	enc, err := os.ReadFile(encPath)
	if err != nil {
		t.Fatal(err)
	}
	headerLen, recs := parseTestV2Records(t, enc)
	if len(recs) != 12 {
		t.Fatalf("records = %d, want 12 (11 data + final empty)", len(recs))
	}
	for i, rec := range recs {
		switch {
		case i < 10:
			if rec.final || rec.length != chunk {
				t.Fatalf("record %d = %+v, want full non-final chunk", i, rec)
			}
		case i == 10:
			if rec.final || rec.length != 123 {
				t.Fatalf("record %d = %+v, want 123-byte non-final chunk", i, rec)
			}
		default:
			if !rec.final || rec.length != 0 {
				t.Fatalf("record %d = %+v, want final empty chunk", i, rec)
			}
		}
	}
	if len(enc) <= len(plain) {
		t.Fatalf("encrypted size %d not larger than plaintext %d", len(enc), len(plain))
	}
	if len(enc) > len(plain)+headerLen+12*(5+gcmTagSize)+chunk {
		t.Fatalf("encrypted size %d has excessive overhead", len(enc))
	}
	outPath := filepath.Join(dir, "out.zip")
	if err := DecryptFile(encPath, outPath, testPass); err != nil {
		t.Fatalf("DecryptFile: %v", err)
	}
	got, err := os.ReadFile(outPath)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, plain) {
		t.Fatal("stream round trip mismatch")
	}
}

func itoaTest(n int) string {
	if n == 0 {
		return "0"
	}
	var b [20]byte
	i := len(b)
	for n > 0 {
		i--
		b[i] = byte('0' + n%10)
		n /= 10
	}
	return string(b[i:])
}
