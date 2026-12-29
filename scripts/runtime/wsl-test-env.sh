#!/usr/bin/env bash
# Shared WSL helper for runtime acceptance scripts: prepares a dedicated user
# (ptcore) + key + independent sshd instance on port 2223 so scripts never
# disturb the shared 2222 instance or the main test user.

WSL_DISTRO="${WSL_DISTRO:-Ubuntu-24.04}"
PT_SSH_PORT="${PT_SSH_PORT:-2223}"
PT_SSH_USER="${PT_SSH_USER:-ptcore}"
PT_WSL_DIR="/tmp/pt-core-wt"

wsl_run_script() { # reads a bash script from stdin, runs as root in WSL
  wsl.exe -d "$WSL_DISTRO" -u root -- bash -s
}

ensure_wsl_ssh_env() {
  wsl_run_script <<'WSL_EOF'
set -e
id ptcore >/dev/null 2>&1 || useradd -m -s /bin/bash ptcore
echo "ptcore:ptcore-temp-pass-7731" | chpasswd
mkdir -p /tmp/pt-core-wt /run/sshd
if [ ! -f /tmp/pt-core-wt/id_ed25519 ]; then
  ssh-keygen -t ed25519 -N "" -f /tmp/pt-core-wt/id_ed25519 -q
fi
mkdir -p /home/ptcore/.ssh
touch /home/ptcore/.ssh/authorized_keys
grep -qF "$(cat /tmp/pt-core-wt/id_ed25519.pub)" /home/ptcore/.ssh/authorized_keys \
  || cat /tmp/pt-core-wt/id_ed25519.pub >> /home/ptcore/.ssh/authorized_keys
chown -R ptcore:ptcore /home/ptcore/.ssh
chmod 700 /home/ptcore/.ssh
chmod 600 /home/ptcore/.ssh/authorized_keys
cat > /tmp/pt-core-wt/sshd_config <<'CFG'
Port 2223
ListenAddress 0.0.0.0
HostKey /etc/ssh/ssh_host_ed25519_key
HostKey /etc/ssh/ssh_host_rsa_key
PasswordAuthentication no
PubkeyAuthentication yes
PermitRootLogin no
UsePAM no
StrictModes no
PrintMotd no
PidFile /tmp/pt-core-wt/sshd.pid
Subsystem sftp internal-sftp
CFG
echo "wsl_env_ready"
WSL_EOF
}

start_wsl_sshd() {
  wsl_run_script <<'WSL_EOF'
set -e
if [ -f /tmp/pt-core-wt/sshd.pid ] && kill -0 "$(cat /tmp/pt-core-wt/sshd.pid)" 2>/dev/null; then
  echo "sshd_running"
  exit 0
fi
rm -f /tmp/pt-core-wt/sshd.pid
/usr/sbin/sshd -f /tmp/pt-core-wt/sshd_config -E /tmp/pt-core-wt/sshd.log
for i in $(seq 1 50); do
  if ss -ltn | grep -q ":2223 "; then echo "sshd_started"; exit 0; fi
  sleep 0.1
done
echo "sshd_start_failed" >&2
exit 1
WSL_EOF
}

stop_wsl_sshd() {
  wsl_run_script <<'WSL_EOF'
pkill -f 'sshd: ptcore' 2>/dev/null || true
if [ -f /tmp/pt-core-wt/sshd.pid ]; then
  kill "$(cat /tmp/pt-core-wt/sshd.pid)" 2>/dev/null || true
  rm -f /tmp/pt-core-wt/sshd.pid
fi
pkill -f '/tmp/pt-core-wt/sshd_config' 2>/dev/null || true
true
WSL_EOF
}

copy_wsl_private_key() { # destination_file
  wsl.exe -d "$WSL_DISTRO" -u root -- bash -lc 'cat /tmp/pt-core-wt/id_ed25519' > "$1"
  chmod 600 "$1"
}
