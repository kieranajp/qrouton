package session

import (
	"crypto/sha256"
	"encoding/binary"
	"strings"
	"sync"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
)

// Hashed picks draw from the first release's values alone, so these counts stay
// fixed when values are added.
const (
	hashedObjects = 32
	hashedInks    = 8
)

const (
	objectPrefix = "SESSION_OBJECT_"
	inkPrefix    = "SESSION_INK_"
)

// Icon is the names a manifest stores, exactly as written. A name this build
// does not know stays in the manifest.
type Icon struct {
	Object string `json:"object"`
	Ink    string `json:"ink"`
}

// ResolvedIcon is an icon this build can draw.
type ResolvedIcon struct {
	Object qroutonv1.SessionObject `json:"object"`
	Ink    qroutonv1.SessionInk    `json:"ink"`
}

func (i ResolvedIcon) names() Icon {
	return Icon{
		Object: strings.ToLower(strings.TrimPrefix(i.Object.String(), objectPrefix)),
		Ink:    strings.ToLower(strings.TrimPrefix(i.Ink.String(), inkPrefix)),
	}
}

// ResolvedIcon is the stored icon, with the slug's hashed pick in place of
// either half that is missing or unknown.
func (m Manifest) ResolvedIcon() ResolvedIcon {
	icon := hashedIcon(m.Slug)
	if v := qroutonv1.SessionObject_value[objectPrefix+strings.ToUpper(m.Icon.Object)]; v != 0 {
		icon.Object = qroutonv1.SessionObject(v)
	}
	if v := qroutonv1.SessionInk_value[inkPrefix+strings.ToUpper(m.Icon.Ink)]; v != 0 {
		icon.Ink = qroutonv1.SessionInk(v)
	}
	return icon
}

func slugHashes(slug string) (object, ink uint64) {
	sum := sha256.Sum256([]byte(slug))
	return binary.BigEndian.Uint64(sum[:8]), binary.BigEndian.Uint64(sum[8:16])
}

func hashedIcon(slug string) ResolvedIcon {
	object, ink := slugHashes(slug)
	return ResolvedIcon{
		Object: qroutonv1.SessionObject(object%hashedObjects + 1),
		Ink:    qroutonv1.SessionInk(ink%hashedInks + 1),
	}
}

// iconPicks is held from the scan until the manifest lands, so simultaneous
// creations count each other.
var iconPicks sync.Mutex

func pickIcon(root, slug string) Icon {
	sessions, err := Scan(root)
	if err != nil {
		return hashedIcon(slug).names()
	}
	return leastUsedIcon(slug, sessions).names()
}

func leastUsedIcon(slug string, sessions []Manifest) ResolvedIcon {
	objects := map[qroutonv1.SessionObject]int{}
	inks := map[qroutonv1.SessionInk]int{}
	pairs := map[ResolvedIcon]int{}
	for _, m := range sessions {
		icon := m.ResolvedIcon()
		objects[icon.Object]++
		inks[icon.Ink]++
		pairs[icon]++
	}
	objectHash, inkHash := slugHashes(slug)

	tied := fewest(enumValues[qroutonv1.SessionObject](qroutonv1.SessionObject_name), func(o qroutonv1.SessionObject) int { return objects[o] })
	object := tied[objectHash%uint64(len(tied))]

	tiedInks := fewest(enumValues[qroutonv1.SessionInk](qroutonv1.SessionInk_name), func(i qroutonv1.SessionInk) int { return pairs[ResolvedIcon{object, i}] })
	tiedInks = fewest(tiedInks, func(i qroutonv1.SessionInk) int { return inks[i] })
	return ResolvedIcon{Object: object, Ink: tiedInks[inkHash%uint64(len(tiedInks))]}
}

// enumValues lists an enum's values in order, without the unspecified zero.
func enumValues[E ~int32](names map[int32]string) []E {
	out := make([]E, 0, len(names))
	for v := int32(1); int(v) < len(names); v++ {
		out = append(out, E(v))
	}
	return out
}

func fewest[E any](values []E, count func(E) int) []E {
	var out []E
	low := 0
	for _, v := range values {
		n := count(v)
		if len(out) == 0 || n < low {
			out, low = nil, n
		}
		if n == low {
			out = append(out, v)
		}
	}
	return out
}
