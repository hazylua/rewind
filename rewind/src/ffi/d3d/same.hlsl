// Adds to a counter for every 4x4 block that differs between two textures.

#define ROOT_SIGNATURE "DescriptorTable(SRV(t0, numDescriptors = 2)), UAV(u0)"

Texture2D<float4> one : register(t0);
Texture2D<float4> other : register(t1);
RWByteAddressBuffer differences : register(u0);

[RootSignature(ROOT_SIGNATURE)]
[numthreads(8, 8, 1)]
void main(uint2 id : SV_DispatchThreadID)
{
    bool differs = false;
    // Outside the textures both reads return zero.
    for (uint i = 0; i < 16; i++)
    {
        uint2 pixel = id * 4 + uint2(i & 3, i >> 2);
        differs = differs || any(one[pixel].rgb != other[pixel].rgb);
    }
    if (differs)
        differences.InterlockedAdd(0, 1);
}
