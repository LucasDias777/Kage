// Diz se dois quadros são diferentes. O programa usa o same.cso, feito com:
//   fxc /nologo /T cs_5_0 /O3 /Qstrip_reflect /Qstrip_debug /Fo same.cso same.hlsl
Texture2D<float4> before : register(t0);
Texture2D<float4> after : register(t1);
globallycoherent RWByteAddressBuffer changed : register(u0);

// Cada linha de execução cuida de um bloco de 8 x 8 pixels e desiste assim que outra achou diferença.
[numthreads(8, 8, 1)]
void main(uint3 block : SV_DispatchThreadID)
{
    if (changed.Load(0))
        return;
    bool differs = false;
    [loop] for (uint i = 0; i < 64; i++)
    {
        uint3 at = uint3(block.xy * 8 + uint2(i & 7, i >> 3), 0);
        differs = differs || any(before.Load(at) != after.Load(at));
    }
    if (differs)
        changed.Store(0, 1);
}
