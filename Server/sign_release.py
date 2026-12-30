#!/usr/bin/env python3
import hashlib
from pathlib import Path

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding

ROOT = Path(__file__).resolve().parent.parent
PRIVATE_KEY = ROOT / "Res" / "rsa_private.pem"
PUBLIC_KEY = ROOT / "Res" / "rsa_public.pem"
PUBLISH = ROOT / "Publish"
FILES = ("Helper.exe", "Daemon.exe")
PSS = padding.PSS(mgf=padding.MGF1(hashes.SHA256()), salt_length=32)


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def main() -> None:
    private_key = serialization.load_pem_private_key(PRIVATE_KEY.read_bytes(), password=None)
    public_key = serialization.load_pem_public_key(PUBLIC_KEY.read_bytes())
    for name in FILES:
        path = PUBLISH / name
        if not path.is_file():
            raise SystemExit(f"missing {path}")
        data = path.read_bytes()
        signature = private_key.sign(data, PSS, hashes.SHA256())
        public_key.verify(signature, data, PSS, hashes.SHA256())
        sig_path = PUBLISH / f"{name}.sig"
        sig_path.write_text(signature.hex() + "\n", encoding="ascii")
        print(f"signed {name} {file_sha256(path)} {sig_path.name}")


if __name__ == "__main__":
    main()
