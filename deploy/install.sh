#!/bin/bash
# Sovereign V4 Systemd Service Installation Script
# Run as root: sudo ./install.sh

set -e

INSTALL_DIR="/opt/sovereign-v4"
SERVICE_FILE="/etc/systemd/system/sovereign-v4.service"
USER="trading"
GROUP="trading"

echo "========================================"
echo "  Sovereign V4 Service Installation"
echo "========================================"

# Check if running as root
if [ "$EUID" -ne 0 ]; then
    echo "ERROR: Please run as root (sudo ./install.sh)"
    exit 1
fi

# Create trading user if doesn't exist
if ! id "$USER" &>/dev/null; then
    echo "[1/7] Creating user '$USER'..."
    useradd -r -s /bin/false -d $INSTALL_DIR $USER
else
    echo "[1/7] User '$USER' already exists"
fi

# Create installation directory
echo "[2/7] Creating installation directory..."
mkdir -p $INSTALL_DIR
mkdir -p $INSTALL_DIR/logs
mkdir -p $INSTALL_DIR/state
mkdir -p $INSTALL_DIR/config

# Build release binary
echo "[3/7] Building release binary..."
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(dirname "$SCRIPT_DIR")"
cd "$PROJECT_DIR"
cargo build --release --bin ict_paper_trade

# Copy files
echo "[4/7] Copying files to $INSTALL_DIR..."
cp target/release/ict_paper_trade $INSTALL_DIR/
cp -r config/* $INSTALL_DIR/config/ 2>/dev/null || true
cp deploy/sovereign-v4.service $SERVICE_FILE

# Set permissions
echo "[5/7] Setting permissions..."
chown -R $USER:$GROUP $INSTALL_DIR
chmod 755 $INSTALL_DIR/ict_paper_trade
chmod 750 $INSTALL_DIR/logs
chmod 750 $INSTALL_DIR/state

# Reload systemd and enable service
echo "[6/7] Enabling systemd service..."
systemctl daemon-reload
systemctl enable sovereign-v4.service

echo "[7/7] Installation complete!"
echo ""
echo "========================================"
echo "  INSTALLATION COMPLETE"
echo "========================================"
echo ""
echo "Commands:"
echo "  Start:   sudo systemctl start sovereign-v4"
echo "  Stop:    sudo systemctl stop sovereign-v4"
echo "  Status:  sudo systemctl status sovereign-v4"
echo "  Logs:    sudo journalctl -u sovereign-v4 -f"
echo "  Restart: sudo systemctl restart sovereign-v4"
echo ""
echo "Service will auto-restart on crash and start on boot."
echo ""
echo "To modify config, edit: $INSTALL_DIR/config/"
echo "To change account ID, edit: $SERVICE_FILE"
echo "  Then run: sudo systemctl daemon-reload && sudo systemctl restart sovereign-v4"
echo ""
