{{- define "rustmap.selector" -}}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/name: rustmapserver
{{- end }}

{{- define "rustmap.validate" -}}
{{- $v := .Values -}}
{{- if not (has $v.maintenance (list "normal" "stopped" "verify")) }}
{{- fail "maintenance must be normal, stopped or verify" }}
{{- end }}
{{- if not (has $v.cache.type (list "existingClaim" "emptyDir")) }}
{{- fail "cache.type must be existingClaim or emptyDir" }}
{{- end }}
{{- if and $v.config.cache.enabled (eq $v.cache.type "existingClaim") }}
{{- if or (gt (int $v.replicaCount) 1) $v.autoscaling.enabled }}
{{- fail "A single cache PVC requires one replica with autoscaling disabled. Use cache.type=emptyDir for scaling" }}
{{- end }}
{{- if eq $v.charts.existingClaim $v.cache.existingClaim }}
{{- fail "Use a separate PVC for the S-57 cache" }}
{{- end }}
{{- end }}
{{- if $v.autoscaling.enabled }}
{{- if or (gt (int $v.autoscaling.minReplicas) (int $v.autoscaling.maxReplicas)) (empty $v.resources.requests.cpu) (not (regexMatch "[1-9]" (toString $v.resources.requests.cpu))) }}
{{- fail "Autoscaling requires positive CPU requests, targetCPU and valid replica bounds" }}
{{- end }}
{{- end }}
{{- if and $v.config.server.metrics_listen (ne $v.config.server.metrics_listen "0.0.0.0:9090") }}
{{- fail "config.server.metrics_listen must be 0.0.0.0:9090 for this Service" }}
{{- end }}
{{- if and (or $v.monitoring.serviceMonitor $v.monitoring.rules) (not $v.config.server.metrics_listen) }}
{{- fail "Monitoring requires config.server.metrics_listen" }}
{{- end }}
{{- if and $v.networkPolicy.enabled (or (empty $v.networkPolicy.ingressFrom) (and $v.config.server.metrics_listen (empty $v.networkPolicy.metricsFrom))) }}
{{- fail "Supply allowed NetworkPolicy peers" }}
{{- end }}
{{- end }}
