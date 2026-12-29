//go:build ignore

// Writes qrouton's two sounds beside this file.
package main

import (
	"bytes"
	"encoding/binary"
	"math"
	"math/rand"
	"os"
)

const (
	rate = 48000
	tail = .6
)

type note struct {
	key       int
	at, level float64
}

func hz(key int) float64 { return 440 * math.Pow(2, float64(key-69)/12) }

// Struck wood: a bar's partials sit near 1, 4 and 10 times the root.
func strike(f, t float64) float64 {
	v := math.Sin(2*math.Pi*f*t) * math.Exp(-t/.16)
	v += .28 * math.Sin(2*math.Pi*f*3.93*t) * math.Exp(-t/.045)
	v += .10 * math.Sin(2*math.Pi*f*9.8*t) * math.Exp(-t/.014)
	return v * (1 - math.Exp(-t/.0012))
}

func render(notes []note) []float64 {
	out := make([]float64, int((notes[len(notes)-1].at+tail)*rate))
	r := rand.New(rand.NewSource(7))
	low, high := 0., 0.
	for _, n := range notes {
		start := int(n.at * rate)
		for i := start; i < len(out); i++ {
			t := float64(i-start) / rate
			s := strike(hz(n.key), t)
			if t < .06 {
				low += .35 * (r.Float64()*2 - 1 - low)
				high += .05 * (low - high)
				grain := math.Exp(-t/.007) + .5*math.Exp(-math.Abs(t-.016)/.003)
				s += .25 * (low - high) * grain
			}
			out[i] += n.level * s
		}
	}
	peak := 0.
	for i := range out {
		if left := float64(len(out)-i) / rate; left < .04 {
			out[i] *= left / .04
		}
		peak = math.Max(peak, math.Abs(out[i]))
	}
	for i := range out {
		out[i] *= math.Pow(10, -9./20) / peak
	}
	return out
}

func write(path string, samples []float64) {
	var b bytes.Buffer
	size := uint32(len(samples) * 2)
	b.WriteString("RIFF")
	binary.Write(&b, binary.LittleEndian, 36+size)
	b.WriteString("WAVEfmt ")
	for _, v := range []any{uint32(16), uint16(1), uint16(1), uint32(rate), uint32(rate * 2), uint16(2), uint16(16)} {
		binary.Write(&b, binary.LittleEndian, v)
	}
	b.WriteString("data")
	binary.Write(&b, binary.LittleEndian, size)
	for _, v := range samples {
		binary.Write(&b, binary.LittleEndian, int16(math.Round(v*32767)))
	}
	if err := os.WriteFile(path, b.Bytes(), 0o644); err != nil {
		panic(err)
	}
}

func main() {
	// 130 ms apart: the time a pressed key takes to spring back.
	write("finished.wav", render([]note{{67, 0, .75}, {72, .13, 1}}))
	write("needs-you.wav", render([]note{{67, 0, .75}, {72, .13, .85}, {74, .26, 1}}))
}
