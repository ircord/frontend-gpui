// Web Cryptography (https://w3c.github.io/webcrypto/): random values, UUIDs
// and digests.

partial interface Window {
  [SameObject] readonly attribute Crypto crypto;
};

[Exposed=*]
interface Crypto {
  [SecureContext] readonly attribute SubtleCrypto subtle;
  ArrayBufferView getRandomValues(ArrayBufferView array);
  [SecureContext] DOMString randomUUID();
};

typedef (object or DOMString) AlgorithmIdentifier;

[SecureContext, Exposed=*]
interface SubtleCrypto {
  Promise<ArrayBuffer> digest(AlgorithmIdentifier algorithm, BufferSource data);
};
