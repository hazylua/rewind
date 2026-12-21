// Converts RGB to NV12 (BT.709, limited range), scaling and letterboxing in the
// same pass. Each thread writes one chroma sample and the four luma samples
// around it.

#define ROOT_SIGNATURE \
    "RootConstants(num32BitConstants = 10, b0)," \
    "DescriptorTable(SRV(t0), UAV(u0, numDescriptors = 2))," \
    "StaticSampler(s0, filter = FILTER_MIN_MAG_LINEAR_MIP_POINT," \
    "addressU = TEXTURE_ADDRESS_CLAMP, addressV = TEXTURE_ADDRESS_CLAMP)"

// In pixels, except `texel`, which is the size of one source pixel in 0 to 1.
cbuffer Placement : register(b0)
{
    float2 source_origin;
    float2 source_size;
    float2 target_origin;
    float2 target_size;
    float2 texel;
};

Texture2D<float4> source : register(t0);
RWTexture2D<unorm float> luma : register(u0);
RWTexture2D<unorm float2> chroma : register(u1);
SamplerState bilinear : register(s0);

// The colour at a point of the video, black outside the picture.
float3 colour_at(float2 position)
{
    float2 inside = (position - target_origin) / target_size;
    if (any(inside < 0) || any(inside > 1))
        return 0;
    float2 from = source_origin + inside * source_size;
    from = clamp(from, source_origin + 0.5, source_origin + source_size - 0.5);
    return source.SampleLevel(bilinear, from * texel, 0).rgb;
}

float brightness(float3 colour)
{
    return dot(colour, float3(0.2126, 0.7152, 0.0722));
}

[RootSignature(ROOT_SIGNATURE)]
[numthreads(8, 8, 1)]
void main(uint2 id : SV_DispatchThreadID)
{
    uint2 corner = id * 2;
    for (uint i = 0; i < 4; i++)
    {
        uint2 pixel = corner + uint2(i & 1, i >> 1);
        luma[pixel] = (16 + 219 * brightness(colour_at(pixel + 0.5))) / 255;
    }

    // NV12 chroma sits on the left luma column, halfway between the two rows.
    // Both points lie between pixels, so each reads four of them.
    float3 colour = (colour_at(corner + float2(0, 1)) + colour_at(corner + float2(1, 1))) / 2;
    float grey = brightness(colour);
    float2 difference = float2((colour.b - grey) / 1.8556, (colour.r - grey) / 1.5748);
    chroma[id] = (128 + 224 * difference) / 255;
}
