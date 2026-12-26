package backup

import (
	"crypto/cipher"
	"crypto/rand"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"math"
	"os"
)

// ChunkSize is the fixed plaintext chunk size for v2 encrypted backups.
const ChunkSize = 1 << 20

var writeChunkSize = ChunkSize

// UseChunkSizeForTests overrides the v2 plaintext chunk size so tests can
// exercise multi-chunk files without writing large payloads. It affects
// EncryptFile and DecryptFile/Decrypt while active, and returns a function
// restoring the previous size. Never call it from non-test code.
func UseChunkSizeForTests(n int) (restore func()) {
	if n <= 0 {
		n = ChunkSize
	}
	prev := writeChunkSize
	writeChunkSize = n
	return func() { writeChunkSize = prev }
}

// IsEncryptedFile reports whether path starts with the .sqlbackup magic.
func IsEncryptedFile(path string) (bool, error) {
	f, err := os.Open(path)
	if err != nil {
		return false, err
	}
	defer f.Close()
	var prefix [len(magic)]byte
	if _, err := io.ReadFull(f, prefix[:]); err != nil {
		if errors.Is(err, io.EOF) || errors.Is(err, io.ErrUnexpectedEOF) {
			return false, nil
		}
		return false, err
	}
	return string(prefix[:]) == magic, nil
}

// EncryptFile encrypts plainPath into outPath using the streaming v2 format.
// outPath is created with mode 0600 and removed if encryption fails.
func EncryptFile(plainPath, outPath, pass string) (err error) {
	if err := validatePassphrase(pass); err != nil {
		return err
	}
	in, err := os.Open(plainPath)
	if err != nil {
		return fmt.Errorf("open plaintext backup: %w", err)
	}
	defer in.Close()
	out, err := os.OpenFile(outPath, os.O_WRONLY|os.O_CREATE|os.O_TRUNC, 0o600)
	if err != nil {
		return fmt.Errorf("create encrypted backup: %w", err)
	}
	ok := false
	defer func() {
		if !ok {
			_ = out.Close()
			_ = os.Remove(outPath)
		}
	}()
	if err := encryptV2(in, out, pass); err != nil {
		return err
	}
	if err := out.Close(); err != nil {
		return fmt.Errorf("close encrypted backup: %w", err)
	}
	ok = true
	return nil
}

func encryptV2(in io.Reader, w io.Writer, pass string) error {
	salt := make([]byte, saltSize)
	baseNonce := make([]byte, nonceSize)
	if _, err := rand.Read(salt); err != nil {
		return fmt.Errorf("generate salt: %w", err)
	}
	if _, err := rand.Read(baseNonce); err != nil {
		return fmt.Errorf("generate nonce: %w", err)
	}
	header := buildV2Header(salt, baseNonce)
	kp := writeParams
	gcm, err := newGCM(deriveKey(pass, salt, kp.time, kp.memKiB, kp.threads))
	if err != nil {
		return err
	}
	if err := writeFull(w, header); err != nil {
		return fmt.Errorf("write backup header: %w", err)
	}
	chunkSize := writeChunkSize
	if chunkSize <= 0 {
		chunkSize = ChunkSize
	}
	buf := make([]byte, chunkSize)
	var idx uint64
	for {
		n, readErr := io.ReadFull(in, buf)
		switch {
		case readErr == nil:
			if idx == math.MaxUint64 {
				return errors.New("backup is too large")
			}
			if err := writeEncryptedChunk(w, gcm, header, baseNonce, idx, false, buf[:n]); err != nil {
				return err
			}
			idx++
		case errors.Is(readErr, io.EOF):
			if idx == math.MaxUint64 {
				return errors.New("backup is too large")
			}
			return writeEncryptedChunk(w, gcm, header, baseNonce, idx, true, nil)
		case errors.Is(readErr, io.ErrUnexpectedEOF):
			if idx == math.MaxUint64 {
				return errors.New("backup is too large")
			}
			if err := writeEncryptedChunk(w, gcm, header, baseNonce, idx, false, buf[:n]); err != nil {
				return err
			}
			idx++
			if idx == math.MaxUint64 {
				return errors.New("backup is too large")
			}
			return writeEncryptedChunk(w, gcm, header, baseNonce, idx, true, nil)
		default:
			return fmt.Errorf("read plaintext backup: %w", readErr)
		}
	}
}

func buildV2Header(salt, baseNonce []byte) []byte {
	header := make([]byte, 0, len(magic)+3+len(salt)+9+len(baseNonce))
	header = append(header, magic...)
	header = append(header, formatVersionV2, kdfArgon2id, byte(len(salt)))
	header = append(header, salt...)
	kp := writeParams
	header = binary.BigEndian.AppendUint32(header, kp.time)
	header = binary.BigEndian.AppendUint32(header, kp.memKiB)
	header = append(header, kp.threads)
	header = append(header, baseNonce...)
	return header
}

func writeEncryptedChunk(w io.Writer, gcm cipher.AEAD, header, baseNonce []byte, idx uint64, final bool, plain []byte) error {
	var flags byte
	if final {
		flags = 1
	}
	nonce := chunkNonce(baseNonce, idx)
	aad := chunkAAD(header, idx, final)
	rec := make([]byte, 5, 5+len(plain)+gcmTagSize)
	rec[0] = flags
	binary.BigEndian.PutUint32(rec[1:5], uint32(len(plain)))
	rec = gcm.Seal(rec, nonce, plain, aad)
	if err := writeFull(w, rec); err != nil {
		if final {
			return fmt.Errorf("write final backup chunk: %w", err)
		}
		return fmt.Errorf("write backup chunk: %w", err)
	}
	return nil
}

// DecryptFile decrypts a v1 or v2 encrypted backup at inPath into outPath.
// outPath is created with mode 0600 and removed if decryption fails, before
// the plaintext is trusted by the caller.
func DecryptFile(inPath, outPath, pass string) (err error) {
	in, err := os.Open(inPath)
	if err != nil {
		return fmt.Errorf("read backup: %w", err)
	}
	defer in.Close()
	version, err := encryptedFileVersion(in)
	if err != nil {
		return err
	}
	if version != formatVersionV1 && version != formatVersionV2 {
		return fmt.Errorf("unsupported backup format version %d", version)
	}
	if _, err := in.Seek(0, io.SeekStart); err != nil {
		return fmt.Errorf("read backup header: %w", err)
	}
	out, err := os.OpenFile(outPath, os.O_WRONLY|os.O_CREATE|os.O_TRUNC, 0o600)
	if err != nil {
		return fmt.Errorf("create decrypted backup: %w", err)
	}
	ok := false
	defer func() {
		if !ok {
			_ = out.Close()
			_ = os.Remove(outPath)
		}
	}()
	switch version {
	case formatVersionV1:
		data, err := io.ReadAll(in)
		if err != nil {
			return fmt.Errorf("read backup: %w", err)
		}
		plain, err := decryptV1(data, pass)
		if err != nil {
			return err
		}
		if err := writeFull(out, plain); err != nil {
			return fmt.Errorf("write decrypted backup: %w", err)
		}
	case formatVersionV2:
		if err := decryptV2(in, out, pass); err != nil {
			return err
		}
	}
	if err := out.Close(); err != nil {
		return fmt.Errorf("close decrypted backup: %w", err)
	}
	ok = true
	return nil
}

func encryptedFileVersion(f *os.File) (byte, error) {
	var prefix [len(magic) + 1]byte
	n, err := io.ReadFull(f, prefix[:])
	if err != nil {
		if errors.Is(err, io.EOF) || errors.Is(err, io.ErrUnexpectedEOF) {
			if n >= len(magic) && string(prefix[:len(magic)]) == magic {
				return 0, errors.New("encrypted backup is truncated")
			}
			return 0, errors.New("not an encrypted backup file")
		}
		return 0, fmt.Errorf("read backup header: %w", err)
	}
	if string(prefix[:len(magic)]) != magic {
		return 0, errors.New("not an encrypted backup file")
	}
	return prefix[len(magic)], nil
}

func decryptV2(r io.Reader, w io.Writer, pass string) error {
	header, salt, kp, baseNonce, err := readV2Header(r)
	if err != nil {
		return err
	}
	gcm, err := newGCM(deriveKey(pass, salt, kp.time, kp.memKiB, kp.threads))
	if err != nil {
		return err
	}
	chunkSize := writeChunkSize
	if chunkSize <= 0 {
		chunkSize = ChunkSize
	}
	var idx uint64
	for {
		if idx == math.MaxUint64 {
			return ErrWrongPassphrase
		}
		var rh [5]byte
		if _, err := io.ReadFull(r, rh[:]); err != nil {
			return ErrWrongPassphrase
		}
		flags := rh[0]
		if flags&^byte(1) != 0 {
			return ErrWrongPassphrase
		}
		final := flags&1 == 1
		length := binary.BigEndian.Uint32(rh[1:])
		if int64(length) > int64(chunkSize) {
			return ErrWrongPassphrase
		}
		if final && length != 0 {
			return ErrWrongPassphrase
		}
		if !final && length == 0 {
			return ErrWrongPassphrase
		}
		ciphertext := make([]byte, int(length)+gcmTagSize)
		if _, err := io.ReadFull(r, ciphertext); err != nil {
			return ErrWrongPassphrase
		}
		nonce := chunkNonce(baseNonce, idx)
		aad := chunkAAD(header, idx, final)
		plain, err := gcm.Open(nil, nonce, ciphertext, aad)
		if err != nil {
			return ErrWrongPassphrase
		}
		if final {
			if len(plain) != 0 {
				return ErrWrongPassphrase
			}
			trailing, err := hasTrailingByte(r)
			if err != nil {
				return fmt.Errorf("read backup: %w", err)
			}
			if trailing {
				return ErrWrongPassphrase
			}
			return nil
		}
		if len(plain) > 0 {
			if err := writeFull(w, plain); err != nil {
				return fmt.Errorf("write decrypted backup: %w", err)
			}
		}
		idx++
	}
}

func readV2Header(r io.Reader) (header, salt []byte, kp kdfParams, baseNonce []byte, err error) {
	magicBuf := make([]byte, len(magic))
	if _, err := io.ReadFull(r, magicBuf); err != nil {
		return nil, nil, kp, nil, ErrWrongPassphrase
	}
	if string(magicBuf) != magic {
		return nil, nil, kp, nil, errors.New("not an encrypted backup file")
	}
	header = append(header, magicBuf...)
	b3 := make([]byte, 3)
	if _, err := io.ReadFull(r, b3); err != nil {
		return nil, nil, kp, nil, ErrWrongPassphrase
	}
	if b3[0] != formatVersionV2 {
		return nil, nil, kp, nil, fmt.Errorf("unsupported backup format version %d", b3[0])
	}
	if b3[1] != kdfArgon2id {
		return nil, nil, kp, nil, fmt.Errorf("unsupported backup kdf %d", b3[1])
	}
	saltLen := int(b3[2])
	if saltLen < 16 || saltLen > 32 {
		return nil, nil, kp, nil, errors.New("invalid backup salt length")
	}
	header = append(header, b3...)
	salt = make([]byte, saltLen)
	if _, err := io.ReadFull(r, salt); err != nil {
		return nil, nil, kp, nil, ErrWrongPassphrase
	}
	header = append(header, salt...)
	params := make([]byte, 9)
	if _, err := io.ReadFull(r, params); err != nil {
		return nil, nil, kp, nil, ErrWrongPassphrase
	}
	kp.time = binary.BigEndian.Uint32(params[0:4])
	kp.memKiB = binary.BigEndian.Uint32(params[4:8])
	kp.threads = params[8]
	if !kdfAllowed(kp.time, kp.memKiB, kp.threads) {
		return nil, nil, kp, nil, errors.New("invalid backup kdf parameters")
	}
	header = append(header, params...)
	baseNonce = make([]byte, nonceSize)
	if _, err := io.ReadFull(r, baseNonce); err != nil {
		return nil, nil, kp, nil, ErrWrongPassphrase
	}
	header = append(header, baseNonce...)
	return header, salt, kp, baseNonce, nil
}

func chunkNonce(base []byte, idx uint64) []byte {
	nonce := make([]byte, len(base))
	copy(nonce, base)
	off := len(nonce) - 8
	binary.BigEndian.PutUint64(nonce[off:], binary.BigEndian.Uint64(base[off:])^idx)
	return nonce
}

func chunkAAD(header []byte, idx uint64, final bool) []byte {
	aad := make([]byte, len(header)+8+1)
	copy(aad, header)
	binary.BigEndian.PutUint64(aad[len(header):], idx)
	if final {
		aad[len(header)+8] = 1
	}
	return aad
}

func hasTrailingByte(r io.Reader) (bool, error) {
	var b [1]byte
	for {
		n, err := r.Read(b[:])
		if n > 0 {
			return true, nil
		}
		if err != nil {
			if errors.Is(err, io.EOF) {
				return false, nil
			}
			return false, err
		}
	}
}

func writeFull(w io.Writer, b []byte) error {
	for len(b) > 0 {
		n, err := w.Write(b)
		if err != nil {
			return err
		}
		if n <= 0 {
			return io.ErrShortWrite
		}
		b = b[n:]
	}
	return nil
}
