#!/bin/sh
# CryptoTokenKit only hands out readers to binaries carrying the
# com.apple.security.smartcard entitlement, so compile + ad-hoc sign.
set -e
cd "$(dirname "$0")"
swiftc -O card.swift -o card
codesign -f -s - --entitlements smartcard.entitlements card
echo "Built ./card"
