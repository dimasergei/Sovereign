from PIL import Image, ImageDraw

def create_pure_black_cohesive_icon(input_path, output_path):
    # 1. Create a 1024x1024 PURE TRANSPARENT canvas
    icon = Image.new("RGBA", (1024, 1024), (0, 0, 0, 0))
    
    # 2. Create the macOS Squircle Mask
    mask = Image.new("L", (1024, 1024), 0)
    draw_mask = ImageDraw.Draw(mask)
    # Using 1024x1024 but with a standard macOS radius
    # To be absolutely sure no white border appears, we will DRAW our own black squircle
    draw_mask.rounded_rectangle([0, 0, 1024, 1024], radius=180, fill=255)
    
    # 3. Create a SOLID BLACK layer and apply the squircle mask
    # This gives us a perfect black squircle with NO border
    black_squircle = Image.new("RGBA", (1024, 1024), (0, 0, 0, 255))
    icon.paste(black_squircle, (0, 0), mask)
    
    # 4. Extract ONLY the 'S' from the center of the source
    orig = Image.open(input_path).convert("RGBA")
    orig = orig.resize((1024, 1024), Image.Resampling.LANCZOS)
    
    # CRITICAL: We only look for the white 'S' in the CENTER 60% of the image
    # This physically ignores any white borders or squircles in the AI source image
    orig_data = list(orig.getdata())
    icon_pixels = list(icon.getdata())
    
    center_margin = 200 # Skip pixels near the edges
    
    for y in range(1024):
        for x in range(1024):
            i = y * 1024 + x
            # Only process pixels if they are not near the icon's edge
            if x > center_margin and x < (1024 - center_margin) and y > center_margin and y < (1024 - center_margin):
                r, g, b, a = orig_data[i]
                brightness = (r + g + b) / 3
                # If it's bright AND inside our center zone, it's the 'S'
                if brightness > 120:
                    icon_pixels[i] = (255, 255, 255, 255)
            
    icon.putdata(icon_pixels)
    
    # 5. Final output
    icon.save(output_path, "PNG")

if __name__ == "__main__":
    source_path = "/Users/dimitrischiau/.gemini/antigravity/brain/6d0355d1-3486-43bb-8624-e5e39ca3d768/sovereign_icon_sharp_minimal_1769983783185.png"
    create_pure_black_cohesive_icon(source_path, "app_icon_source.png")
