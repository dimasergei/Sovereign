#!/bin/bash
# Sovereign V4 Systemd Service Uninstallation Script
# Run as root: sudo ./uninstall.sh

set -e

INSTALL_DIR="/opt/sovereign-v4"
SERVICE_FILE="/etc/systemd/system/sovereign-v4.service"

echo "========================================"
echo "  Sovereign V4 Service Uninstallation"
echo "========================================"

# Check if running as root
if [ "$EUID" -ne 0 ]; then
    echo "ERROR: Please run as root (sudo ./uninstall.sh)"
    exit 1
fi

# Stop and disable service
echo "[1/3] Stopping and disabling service..."
systemctl stop sovereign-v4.service 2>/dev/null || true
systemctl disable sovereign-v4.service 2>/dev/null || true

# Remove service file
echo "[2/3] Removing service file..."
rm -f $SERVICE_FILE
systemctl daemon-reload

# Ask about data removal
read -p "Remove installation directory $INSTALL_DIR? (y/N) " -n 1 -r
echo
if [[ $REPLY =~ ^[Yy]$ ]]; then
    echo "[3/3] Removing installation directory..."
    rm -rf $INSTALL_DIR
else
    echo "[3/3] Keeping installation directory"
fi

echo ""
echo "Uninstallation complete."
echo ""
