package api

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"io"
	"os"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/hostos"
	"google.golang.org/protobuf/types/known/timestamppb"
)

// AssetChunk is the most one Read answers.
const AssetChunk = 1 << 20

// assetService opens the file afresh for each call, so no handle outlives it.
type assetService struct {
	qroutonv1.UnimplementedAssetServiceServer
	windows *core.Windows
}

func (a *assetService) open(ref *qroutonv1.AssetRef) (*os.File, string, error) {
	switch asset := ref.GetAsset().(type) {
	case *qroutonv1.AssetRef_DeckPath:
		file, err := a.windows.OpenDeckAsset(ref.GetToken(), string(asset.DeckPath))
		return file, "", err
	case *qroutonv1.AssetRef_GalleryIndex:
		return a.windows.OpenGalleryAsset(ref.GetToken(), int(asset.GalleryIndex))
	}
	return nil, "", core.ErrNoSuchAsset
}

func (a *assetService) Stat(_ context.Context, req *qroutonv1.AssetServiceStatRequest) (*qroutonv1.AssetServiceStatResponse, error) {
	file, media, err := a.open(req.GetAsset())
	if err != nil {
		return nil, err
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil {
		return nil, err
	}
	version, err := fileVersion(file, info)
	if err != nil {
		return nil, err
	}
	return &qroutonv1.AssetServiceStatResponse{Size: info.Size(), Modified: timestamppb.New(info.ModTime()), MediaType: media, Version: version}, nil
}

func (a *assetService) Read(_ context.Context, req *qroutonv1.AssetServiceReadRequest) (*qroutonv1.AssetServiceReadResponse, error) {
	file, _, err := a.open(req.GetAsset())
	if err != nil {
		return nil, err
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil {
		return nil, err
	}
	version, err := fileVersion(file, info)
	if err != nil {
		return nil, err
	}
	if !bytes.Equal(version, req.GetVersion()) {
		return nil, ErrAssetChanged
	}
	data := make([]byte, max(0, min(int(req.GetLength()), AssetChunk)))
	n, err := file.ReadAt(data, req.GetOffset())
	if err != nil && !errors.Is(err, io.EOF) {
		return nil, err
	}
	return &qroutonv1.AssetServiceReadResponse{Data: data[:n]}, nil
}

// fileVersion names one generation of a file by device, inode, size and
// modification time to the nanosecond.
func fileVersion(file *os.File, info os.FileInfo) ([]byte, error) {
	volume, id, err := hostos.FileID(file)
	if err != nil {
		return nil, err
	}
	version := binary.BigEndian.AppendUint64(nil, volume)
	version = binary.BigEndian.AppendUint64(version, id)
	version = binary.BigEndian.AppendUint64(version, uint64(info.Size()))
	return binary.BigEndian.AppendUint64(version, uint64(info.ModTime().UnixNano())), nil
}
