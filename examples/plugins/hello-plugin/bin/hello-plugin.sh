#!/bin/sh
# Dotterm 示例插件（POSIX 入口）。非 Windows 环境请把 plugin.yaml 的
# runtime.command 改为 ["bin/hello-plugin.sh"]；Host 使用 `sh <script>` 执行。
read line || exit 2
case "$line" in *'"type":"hello"'*) ;; *) exit 3;; esac
printf '{"type":"ready","plugin_id":"%s"}\n' "$DOTTERM_PLUGIN_ID"
while IFS= read -r line; do
  rid=$(printf '%s' "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"action_id":"greet"'*)
      printf '{"type":"action_result","request_id":"%s","ok":true,"message":"Hello from plugin"}\n' "$rid"
      ;;
    *)
      printf '{"type":"action_result","request_id":"%s","ok":false,"message":"unknown action"}\n' "$rid"
      ;;
  esac
done
