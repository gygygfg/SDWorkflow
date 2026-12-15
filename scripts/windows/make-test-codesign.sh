#!/usr/bin/env bash
# 生成一套**测试用**代码签名证书（自签根 CA + 叶子证书，Code Signing EKU）。
#
#   scripts/windows/make-test-codesign.sh /tmp/opencode/codesign
#
# 产物：
#   root.crt          根 CA（Windows 验签时导入 Root / TrustedPublisher）
#   codesign.crt      叶子证书（带 Code Signing EKU）
#   codesign.key      叶子私钥
#   codesign.pfx      PKCS#12（密码取 SDW_TEST_PFX_PASSWORD，默认 sdw-test）
#
# 这只用于验证「签名 → 安装 → Windows 认签名」这条流水线。自签证书不会被
# 陌生机器信任，生产必须换成 CA 签发的代码签名证书（见 docs/v2/packaging.md）。
set -euo pipefail

OUT="${1:?用法: make-test-codesign.sh <输出目录>}"
PASS="${SDW_TEST_PFX_PASSWORD:-sdw-test}"
mkdir -p "$OUT"

if [ -e "$OUT/root.crt" ] || [ -e "$OUT/codesign.crt" ]; then
  echo "输出目录里已有证书，先清空：$OUT" >&2
  exit 2
fi

# 根 CA：只做 Code Signing。同样要回拨 notBefore（VM 时区偏移），
# 所以用 `openssl ca -selfsign` 而不是 `req -x509`。
openssl req -new -newkey rsa:3072 -sha256 -nodes \
  -keyout "$OUT/root.key" -out "$OUT/root.csr" \
  -subj "/CN=SDWorkflow Test Code Signing Root/O=SDWorkflow Test" >/dev/null 2>&1

cat >"$OUT/ca-root.cnf" <<EOF
[ca]
default_ca = CA_default
[CA_default]
dir = $OUT
database = $OUT/index.txt
new_certs_dir = $OUT
serial = $OUT/serial
default_md = sha256
policy = policy_any
email_in_dn = no
rand_serial = no
unique_subject = no
[policy_any]
commonName = supplied
organizationName = optional
[v3_root]
basicConstraints = critical,CA:TRUE,pathlen:0
keyUsage = critical,keyCertSign,cRLSign
subjectKeyIdentifier = hash
EOF
: >"$OUT/index.txt"
echo 1000 >"$OUT/serial"
ROOT_START="$(date -u -d '-3 days' +%Y%m%d%H%M%SZ)"
openssl ca -batch -notext -selfsign -config "$OUT/ca-root.cnf" -extensions v3_root \
  -keyfile "$OUT/root.key" -startdate "$ROOT_START" \
  -enddate "$(date -u -d '+10 years' +%Y%m%d%H%M%SZ)" \
  -in "$OUT/root.csr" -out "$OUT/root.crt" >/dev/null 2>&1
rm -f "$OUT/root.csr" "$OUT/ca-root.cnf" "$OUT/index.txt" "$OUT/index.txt.old" "$OUT/serial" "$OUT/serial.old"

# 叶子证书：Code Signing EKU（Windows Authenticode 必需）。
# 用 `openssl ca` 而不是 `x509 -req`，因为要能**回拨 notBefore**：验收 VM 的时区
# 可能比宿主机早/晚几个小时，证书 notBefore 落在未来会让 Windows 直接判 UnknownError。
cat >"$OUT/ca.cnf" <<EOF
[ca]
default_ca = CA_default
[CA_default]
dir = $OUT
database = $OUT/index.txt
new_certs_dir = $OUT
serial = $OUT/serial
certificate = $OUT/root.crt
private_key = $OUT/root.key
default_md = sha256
policy = policy_any
email_in_dn = no
rand_serial = no
unique_subject = no
[policy_any]
commonName = supplied
organizationName = optional
[v3_leaf]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
subjectKeyIdentifier = hash
authorityKeyIdentifier = keyid,issuer
EOF
: >"$OUT/index.txt"
echo 1000 >"$OUT/serial"
STARTDATE="$(date -u -d '-2 days' +%Y%m%d%H%M%SZ)"

openssl req -new -newkey rsa:3072 -sha256 -nodes \
  -keyout "$OUT/codesign.key" -out "$OUT/codesign.csr" \
  -subj "/CN=SDWorkflow Test Publisher/O=SDWorkflow Test" >/dev/null 2>&1

openssl ca -batch -notext -config "$OUT/ca.cnf" -extensions v3_leaf \
  -startdate "$STARTDATE" -enddate "$(date -u -d '+3 years' +%Y%m%d%H%M%SZ)" \
  -in "$OUT/codesign.csr" -out "$OUT/codesign.crt" >/dev/null 2>&1

openssl pkcs12 -export -inkey "$OUT/codesign.key" -in "$OUT/codesign.crt" \
  -certfile "$OUT/root.crt" -name "SDWorkflow Test Publisher" \
  -passout "pass:$PASS" -out "$OUT/codesign.pfx" >/dev/null 2>&1

rm -f "$OUT/codesign.csr" "$OUT/ca.cnf" "$OUT/index.txt" "$OUT/index.txt.old" \
  "$OUT/serial" "$OUT/serial.old" "$OUT/root.srl"

openssl x509 -in "$OUT/codesign.crt" -noout -purpose | grep -q '^Code signing : Yes' || {
  echo "生成的叶子证书没有 Code Signing EKU（不应该发生）" >&2
  exit 1
}

echo "root_ca:   $OUT/root.crt"
echo "leaf_cert: $OUT/codesign.crt"
echo "pfx:       $OUT/codesign.pfx (password: $PASS)"
openssl x509 -in "$OUT/codesign.crt" -noout -subject -issuer -dates
