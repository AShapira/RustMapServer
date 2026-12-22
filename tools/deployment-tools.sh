#!/bin/sh
# Pinned CI validators for Linux amd64. The target cluster needs neither tool.
set -eu
mkdir -p "$1"
cd "$1"
curl -fsSL --retry 3 -o kubeconform.tar.gz https://github.com/yannh/kubeconform/releases/download/v0.7.0/kubeconform-linux-amd64.tar.gz
echo 'c31518ddd122663b3f3aa874cfe8178cb0988de944f29c74a0b9260920d115d3  kubeconform.tar.gz' | sha256sum -c -
tar xzf kubeconform.tar.gz kubeconform
curl -fsSL --retry 3 -o prometheus.tar.gz https://github.com/prometheus/prometheus/releases/download/v3.5.0/prometheus-3.5.0.linux-amd64.tar.gz
echo 'e811827af26d822afb09a4f28314f61b618b12cff5369835a67f674d8b46f39a  prometheus.tar.gz' | sha256sum -c -
tar xzf prometheus.tar.gz --strip-components=1 prometheus-3.5.0.linux-amd64/promtool
