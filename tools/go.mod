module github.com/Viper-Boss/RustSimHub/tools

go 1.25.7

// Shared module for offline reference tools. Keep the SDK dependency
// versions aligned with nkn-usage-checkin. The engine, SDK evaluation,
// usage client and NAS bridge keep their own build and trust boundaries.
require (
	github.com/nknorg/nkn-sdk-go v1.4.8
	github.com/nknorg/nkn/v2 v2.2.1-0.20240509224846-24ade56074a3
	github.com/gorilla/websocket v1.5.3
	github.com/nknorg/nkngomobile v0.0.0-20220615081414-671ad1afdfa9
	github.com/Viper-Boss/RustSimHub/tools/nkn-engine v0.0.0
)

require (
	google.golang.org/protobuf v1.33.0 // indirect
	github.com/golang/protobuf v1.5.2 // indirect
	github.com/google/uuid v1.6.0 // indirect
	github.com/hashicorp/errwrap v1.0.0 // indirect
	github.com/hashicorp/go-multierror v1.0.0 // indirect
	github.com/imdario/mergo v0.3.13 // indirect
	github.com/itchyny/base58-go v0.0.5 // indirect
	github.com/nknorg/ncp-go v1.0.5 // indirect
	github.com/patrickmn/go-cache v2.1.0+incompatible // indirect
	github.com/pbnjay/memory v0.0.0-20190104145345-974d429e7ae4 // indirect
	github.com/pborman/uuid v1.2.0 // indirect
	github.com/pion/datachannel v1.6.4 // indirect
	github.com/pion/dtls/v3 v3.1.16 // indirect
	github.com/pion/ice/v4 v4.4.9 // indirect
	github.com/pion/interceptor v0.1.51 // indirect
	github.com/pion/logging v0.2.4 // indirect
	github.com/pion/mdns/v2 v2.2.2 // indirect
	github.com/pion/randutil v0.1.0 // indirect
	github.com/pion/rtcp v1.2.20 // indirect
	github.com/pion/rtp v1.10.6 // indirect
	github.com/pion/sctp v1.12.1 // indirect
	github.com/pion/sdp/v3 v3.0.20 // indirect
	github.com/pion/srtp/v3 v3.1.3 // indirect
	github.com/pion/stun/v4 v4.0.1 // indirect
	github.com/pion/transport/v5 v5.1.5 // indirect
	github.com/pion/turn/v5 v5.1.3 // indirect
	github.com/pion/webrtc/v4 v4.2.29 // indirect
	github.com/wlynxg/anet v0.0.5 // indirect
	golang.org/x/crypto v0.52.0 // indirect
	golang.org/x/mobile v0.0.0-20230301163155-e0f57694e12c // indirect
	golang.org/x/net v0.55.0 // indirect
	golang.org/x/sys v0.45.0 // indirect
	golang.org/x/time v0.14.0 // indirect
)

replace github.com/Viper-Boss/RustSimHub/tools/nkn-engine => ./nkn-engine

// The tagged reference generator uses the original protocol checkout only.
// Never resolve it from a public module proxy during dependency discovery.
replace github.com/human-agent65535/nassimhub-node/proto => ./compat-golden/source/proto
