package api

import (
	"context"
	"strings"
	"unicode/utf8"

	"google.golang.org/grpc"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"
)

// validReplies repairs every string a reply holds, so a file name or a
// document that is not UTF-8 still crosses the wire.
func validReplies(ctx context.Context, req any, _ *grpc.UnaryServerInfo, handler grpc.UnaryHandler) (any, error) {
	resp, err := handler(ctx, req)
	if reply, ok := resp.(proto.Message); ok && err == nil {
		validStrings(reply.ProtoReflect())
	}
	return resp, err
}

// validStrings repairs every string m holds. proto refuses to marshal invalid
// UTF-8, and one such event would end every stream it reached.
func validStrings(m protoreflect.Message) {
	var repairs []func()
	m.Range(func(fd protoreflect.FieldDescriptor, v protoreflect.Value) bool {
		switch {
		case fd.IsMap():
			repairs = append(repairs, validMap(fd, v.Map())...)
		case fd.IsList() && fd.Kind() == protoreflect.StringKind:
			if repaired, ok := validList(m, fd, v.List()); !ok {
				repairs = append(repairs, func() { m.Set(fd, repaired) })
			}
		case fd.IsList() && fd.Kind() == protoreflect.MessageKind:
			list := v.List()
			for i := range list.Len() {
				validStrings(list.Get(i).Message())
			}
		case fd.Kind() == protoreflect.StringKind:
			if s := v.String(); !utf8.ValidString(s) {
				repairs = append(repairs, func() { m.Set(fd, protoreflect.ValueOfString(validUTF8(s))) })
			}
		case fd.Kind() == protoreflect.MessageKind:
			validStrings(v.Message())
		}
		return true
	})
	for _, repair := range repairs {
		repair()
	}
}

// validList answers a repaired copy of a string list, and false, when any of
// its strings is invalid. The list may share its array with the core's own
// slice, so it is never written in place.
func validList(m protoreflect.Message, fd protoreflect.FieldDescriptor, list protoreflect.List) (protoreflect.Value, bool) {
	valid := true
	for i := range list.Len() {
		valid = valid && utf8.ValidString(list.Get(i).String())
	}
	if valid {
		return protoreflect.Value{}, true
	}
	repaired := m.NewField(fd).List()
	for i := range list.Len() {
		repaired.Append(protoreflect.ValueOfString(validUTF8(list.Get(i).String())))
	}
	return protoreflect.ValueOfList(repaired), false
}

// validMap repairs a map's string keys and values in place, and walks its message values.
func validMap(fd protoreflect.FieldDescriptor, m protoreflect.Map) []func() {
	var repairs []func()
	m.Range(func(k protoreflect.MapKey, v protoreflect.Value) bool {
		switch fd.MapValue().Kind() {
		case protoreflect.MessageKind:
			validStrings(v.Message())
		case protoreflect.StringKind:
			if s := v.String(); !utf8.ValidString(s) {
				v = protoreflect.ValueOfString(validUTF8(s))
				repairs = append(repairs, func() { m.Set(k, v) })
			}
		}
		if fd.MapKey().Kind() == protoreflect.StringKind {
			if key := k.String(); !utf8.ValidString(key) {
				repairs = append(repairs, func() {
					m.Clear(k)
					m.Set(protoreflect.ValueOfString(validUTF8(key)).MapKey(), v)
				})
			}
		}
		return true
	})
	return repairs
}

// validUTF8 replaces each invalid byte as encoding/json does, where
// strings.ToValidUTF8 would fold a run of them into one.
func validUTF8(s string) string {
	var out strings.Builder
	for i := 0; i < len(s); {
		r, size := utf8.DecodeRuneInString(s[i:])
		if r == utf8.RuneError && size == 1 {
			out.WriteRune(utf8.RuneError)
		} else {
			out.WriteString(s[i : i+size])
		}
		i += size
	}
	return out.String()
}
